//! `zbm chroot-init` as a chroot's namespaces start it: the process 1 of
//! a process ID namespace, in an empty root of its own, which collects the
//! orphans that come to it, ends on `SIGTERM`, and ends when the thread
//! that started it ends, or before it starts when what started it left.
//! The tests that make namespaces need `CAP_SYS_ADMIN`, and pass without
//! it once the namespace is refused.

#![allow(
    clippy::disallowed_methods,
    clippy::unwrap_used,
    reason = "the tests start the real program in real namespaces and fail loudly"
)]

use std::io;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use zbm_platform::process::{ChrootNamespace, PidSpace, Processes as _, SystemProcesses};
use zbm_platform::{Command, Runner as _, Signal, Stream, SystemRunner};
use zbm_testkit::TempDir;

/// The program under test.
const ZBM: &str = env!("CARGO_BIN_EXE_zbm");

/// The process 1 of a chroot, as `zbm_tools::programs::chroot_init`
/// starts it, from the program under test.
fn init() -> Command {
    Command::new(ZBM)
        .arg("chroot-init")
        .stdout(Stream::Capture)
        .merge_stderr()
        .parent_death_signal(Signal::Kill)
}

/// The system's processes, which the namespaces borrow.
static PROCESSES: SystemProcesses = SystemProcesses;

/// A mount namespace of the calling thread's, `None` without the right
/// to make one.
fn namespace() -> Option<Box<dyn ChrootNamespace + 'static>> {
    match PROCESSES.mount_namespace() {
        Ok(namespace) => Some(namespace),
        Err(error) => {
            assert_eq!(error.kind(), io::ErrorKind::PermissionDenied, "{error}");
            None
        }
    }
}

/// Whether `check` holds within five seconds.
fn soon(mut check: impl FnMut() -> bool) -> bool {
    for _ in 0..500 {
        if check() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    false
}

/// What `script` prints, run with `sh -c` in `space`.
fn inside(space: &PidSpace, script: &str) -> io::Result<String> {
    let command = Command::shell(script).pid_namespace(space.clone());
    let output = SystemRunner.run(&command)?;
    Ok(String::from_utf8(output.stdout).unwrap())
}

/// The processes `proc`, a `proc` of a namespace, lists.
fn processes(proc: &Path) -> Vec<u32> {
    let mut pids: Vec<u32> = std::fs::read_dir(proc)
        .unwrap()
        .filter_map(|entry| entry.ok()?.file_name().to_str()?.parse().ok())
        .collect();
    pids.sort_unstable();
    pids
}

#[test]
fn as_process_1_it_has_an_empty_root_collects_orphans_and_ends_on_sigterm() {
    let thread = std::thread::spawn(|| {
        let Some(mut namespace) = namespace() else {
            return;
        };
        let space = namespace.pid_namespace(&init()).unwrap();
        // The namespace's own `proc`, in the chroot's mount namespace.
        let dir = TempDir::new("zbm-chroot-init");
        let proc = dir.path().to_path_buf();
        let mount = Command::new("mount")
            .args(["-t", "proc", "proc"])
            .arg(&proc)
            .pid_namespace(space.clone());
        assert!(SystemRunner.run(&mount).unwrap().status.is_success());
        let one = proc.join("1");
        let cmdline = std::fs::read(one.join("cmdline")).unwrap();
        assert!(cmdline.ends_with(b"chroot-init\0"), "{cmdline:?}");

        // Once it is set up, which `no_new_privs` ends, its root holds
        // nothing, and its `..` neither, and it has no capability left.
        let status = || std::fs::read_to_string(one.join("status")).unwrap();
        assert!(soon(|| status().contains("NoNewPrivs:\t1")), "{}", status());
        let empty =
            |path: PathBuf| std::fs::read_dir(path).is_ok_and(|mut list| list.next().is_none());
        assert!(empty(one.join("root")));
        assert!(empty(one.join("root/..")));
        let status = status();
        for line in ["CapEff:\t0000000000000000", "CapBnd:\t0000000000000000"] {
            assert!(status.contains(line), "{line} in {status}");
        }

        // A program without CAP_SYS_PTRACE, as a read-only chroot's, may
        // look at its root: it stays dumpable, with no capability left.
        let look = Command::new("ls")
            .arg("-a")
            .arg(one.join("root"))
            .drop_capabilities(1 << 19);
        let looked = SystemRunner.run(&look).unwrap();
        assert!(looked.status.is_success(), "{looked:?}");
        assert_eq!(String::from_utf8(looked.stdout).unwrap(), ".\n..\n");

        // An orphan comes to it, and it collects it.
        inside(&space, "sleep 0.1 & echo $!").unwrap();
        assert!(soon(|| processes(&proc) == [1]), "{:?}", processes(&proc));

        // SIGKILL from inside does nothing; SIGTERM ends it, and with it
        // the namespace, where nothing starts any more.
        inside(&space, "kill -KILL 1").unwrap();
        assert_eq!(inside(&space, "echo started").unwrap(), "started\n");
        assert!(processes(&proc).contains(&1));
        inside(&space, "kill -TERM 1").unwrap();
        let gone = || inside(&space, "true").is_err_and(|error| error.raw_os_error() == Some(12));
        assert!(soon(gone));
        namespace.end().unwrap();
    });
    thread.join().unwrap();
}

#[test]
fn it_ends_with_the_thread_that_started_it() {
    let started = std::thread::spawn(|| {
        let mut namespace = namespace()?;
        namespace.pid_namespace(&init()).unwrap();
        let link = std::fs::read_link("/proc/thread-self").unwrap();
        let children = Path::new("/proc").join(link).join("children");
        let pid: u32 = std::fs::read_to_string(children)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        // Neither killed nor collected by an end: the thread just ends.
        std::mem::forget(namespace);
        Some(pid)
    });
    let Some(pid) = started.join().unwrap() else {
        return;
    };
    let mut status = None;
    assert!(soon(|| {
        status = zbm_sys::try_wait(pid).unwrap();
        status.is_some()
    }));
    assert_eq!(status.map(|status| status & 0x7f), Some(9));
}

#[test]
fn it_ends_at_once_when_what_started_it_left_and_refuses_to_run_as_another_process() {
    let run = |stdin: Stdio| {
        let output = std::process::Command::new(ZBM)
            .arg("chroot-init")
            .stdin(stdin)
            .output()
            .unwrap();
        (
            output.status.code(),
            String::from_utf8(output.stderr).unwrap(),
        )
    };
    let (reader, writer) = io::pipe().unwrap();
    drop(writer);
    assert_eq!(run(Stdio::from(reader)), (Some(0), String::new()));
    let (reader, _writer) = io::pipe().unwrap();
    let refused = "zbm chroot-init: not the process 1 of a namespace\n".to_owned();
    assert_eq!(run(Stdio::from(reader)), (Some(1), refused));
}
