#![allow(
    clippy::disallowed_methods,
    reason = "the tests check the real files and processes"
)]

use std::cell::RefCell;
use std::os::unix::process::ExitStatusExt as _;

use super::*;
use crate::files::RealFiles;

#[test]
fn finds_children_of_real_processes() {
    let processes = SystemProcesses;
    assert_eq!(processes.id(), std::process::id());

    let mut parent = std::process::Command::new("sh")
        .args(["-c", "sleep 30 & wait"])
        .spawn()
        .unwrap();
    let pid = parent.id();
    // The shell starts `sleep` in the background right away; wait for it.
    let mut child = None;
    for _ in 0..500 {
        child = first_child(&RealFiles, pid);
        if child.is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let child = child.expect("the shell started sleep");
    assert_ne!(child, pid);
    assert_eq!(deepest_child(&RealFiles, pid), child);
    assert_eq!(first_child(&RealFiles, child), None);
    assert_eq!(deepest_child(&RealFiles, child), child);

    processes.signal(child, Signal::Terminate).unwrap();
    parent.wait().unwrap();
    assert!(processes.signal(pid, Signal::Terminate).is_err());
}

#[test]
fn a_pid_space_equals_its_clones_alone() {
    let (one, _) = io::pipe().unwrap();
    let (two, _) = io::pipe().unwrap();
    let one = PidSpace::from(OwnedFd::from(one));
    let two = PidSpace::from(OwnedFd::from(two));
    assert_eq!(one.clone(), one);
    assert_ne!(one, two);
}

/// A process with the default namespaces and none of their own.
struct Plain;

impl Processes for Plain {
    fn id(&self) -> u32 {
        1
    }

    fn signal(&self, _pid: u32, _signal: Signal) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn other_processes_make_no_namespaces() {
    let unsupported = |result: io::Result<()>| {
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::Unsupported);
    };
    unsupported(Plain.probe_namespaces(false));
    unsupported(Plain.mount_namespace().map(|_| ()));
    assert!(Plain.in_initial_mount_namespace());
    assert_eq!(
        (Plain.id(), Plain.signal(2, Signal::Kill).is_ok()),
        (1, true)
    );
}

/// What `command` prints, run by the system's runner.
fn printed(command: &Command) -> String {
    use crate::exec::{Runner as _, SystemRunner};
    let output = SystemRunner.run(command).unwrap();
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn a_chroot_s_programs_run_in_its_namespaces_until_they_end() {
    let thread = std::thread::spawn(|| {
        let mounts = || std::fs::read_link("/proc/thread-self/ns/mnt").unwrap();
        let outside = mounts();
        let probed = SystemProcesses.probe_namespaces(true);
        let mut namespace = match SystemProcesses.mount_namespace() {
            Ok(namespace) => namespace,
            Err(error) => {
                assert_eq!(probed.unwrap_err().kind(), error.kind());
                return assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
            }
        };
        probed.unwrap();
        assert_ne!(mounts(), outside);
        // A process 1 says that it is ready.
        let init = Command::shell("echo ready; exec sleep 60").parent_death_signal(Signal::Kill);
        let space = namespace.pid_namespace(&init).unwrap();
        let again = namespace.pid_namespace(&init).unwrap_err();
        assert_eq!(again.kind(), io::ErrorKind::InvalidInput);
        let nested = init.clone().pid_namespace(space.clone());
        let error = namespace.pid_namespace(&nested).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
        let inside = Command::shell("echo $$").pid_namespace(space.clone());
        assert_eq!(printed(&inside), "2\n");
        assert_eq!(printed(&inside), "3\n");
        assert_ne!(printed(&Command::shell("echo $$")), "4\n");
        namespace.end().unwrap();
        assert_eq!(mounts(), outside);
        // The process 1 is gone, and nothing more starts there.
        let error = crate::exec::Runner::run(&crate::exec::SystemRunner, &inside).unwrap_err();
        assert_eq!(error.raw_os_error(), Some(12), "{error}"); // ENOMEM

        // Dropped, the namespace ends too.
        drop(SystemProcesses.mount_namespace().unwrap());
        assert_eq!(mounts(), outside);
        assert!(SystemProcesses.in_initial_mount_namespace());
    });
    thread.join().unwrap();
}

/// What the end of a scripted namespace did, in order.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Step {
    Kill,
    Look,
    Pause,
    Back,
    Later,
}

/// A process 1 that ends at the look `ends_at`, if ever, recording each
/// step in `steps`.
struct Scripted<'a> {
    steps: &'a RefCell<Vec<Step>>,
    ends_at: Option<usize>,
}

impl Stop for Scripted<'_> {
    fn kill(&mut self) {
        self.steps.borrow_mut().push(Step::Kill);
    }

    fn has_ended(&mut self) -> bool {
        let mut steps = self.steps.borrow_mut();
        steps.push(Step::Look);
        let looks = steps.iter().filter(|step| **step == Step::Look).count();
        self.ends_at == Some(looks)
    }
}

/// The process 1 of a scripted end of namespaces.
#[derive(Clone, Copy)]
enum Init1 {
    /// None: no process ID namespace was made.
    Missing,
    /// One that ends at this look.
    EndsAt(usize),
    /// One that never ends.
    Stuck,
}

/// The steps of an end of namespaces with the process 1 `init`, with three
/// looks, whose return gives `back`, and what it logged.
fn ended(init: Init1, back: io::Result<()>) -> (Vec<Step>, io::Result<()>, String) {
    let dir = zbm_testkit::TempDir::new("zbm-platform-end");
    let kmsg = dir.join("kmsg");
    let log = crate::KernelLog::new(&RealFiles, "7", dir.path(), 1)
        .with_device(&kmsg)
        .install();
    let steps = RefCell::new(Vec::new());
    let scripted = |ends_at| Scripted {
        steps: &steps,
        ends_at,
    };
    let init = match init {
        Init1::Missing => None,
        Init1::EndsAt(look) => Some(scripted(Some(look))),
        Init1::Stuck => Some(scripted(None)),
    };
    let mut pause = || steps.borrow_mut().push(Step::Pause);
    let result = end_in_order(
        init,
        3,
        &mut pause,
        || {
            steps.borrow_mut().push(Step::Back);
            back
        },
        |_| steps.borrow_mut().push(Step::Later),
    );
    drop(log);
    let logged = std::fs::read_to_string(&kmsg).unwrap_or_default();
    (steps.into_inner(), result, logged)
}

#[test]
fn the_end_kills_and_waits_for_the_process_1_then_goes_back() {
    use Step::{Back, Kill, Later, Look, Pause};
    let stuck = "a process of the chroot does not end";
    let (steps, result, logged) = ended(Init1::EndsAt(2), Ok(()));
    assert_eq!(steps, [Kill, Look, Pause, Look, Back]);
    result.unwrap();
    assert!(!logged.contains(stuck), "{logged}");

    // Without a process ID namespace, the thread only goes back.
    let (steps, result, logged) = ended(Init1::Missing, Ok(()));
    assert_eq!(steps, [Back]);
    result.unwrap();
    assert!(!logged.contains(stuck), "{logged}");

    // One that does not end in time is collected later, once the thread
    // is back, or stranded, with a warning: the return's result is the
    // end's.
    let refused = io::Error::other("stranded");
    let (steps, result, logged) = ended(Init1::Stuck, Err(refused));
    assert_eq!(steps, [Kill, Look, Pause, Look, Pause, Look, Back, Later]);
    assert_eq!(result.unwrap_err().to_string(), "stranded");
    assert!(logged.contains(stuck), "{logged}");
}

/// What `ready` makes of a process 1 that writes `said`, then ends.
fn ready_after(said: &[u8]) -> io::Result<()> {
    use std::io::Write as _;
    let (reader, mut writer) = io::pipe().unwrap();
    writer.write_all(said).unwrap();
    drop(writer);
    ready(Some(reader))
}

#[test]
fn a_process_1_is_ready_once_it_says_so_and_says_why_not_otherwise() {
    ready_after(b"ready\n").unwrap();
    let error = ready_after(b"zbm chroot-init: Function not implemented\nmore\n").unwrap_err();
    assert_eq!(
        error.to_string(),
        "the process 1 of the namespace is not ready: zbm chroot-init: Function not implemented"
    );
    let error = ready_after(b"").unwrap_err();
    assert_eq!(
        error.to_string(),
        "the process 1 of the namespace ended before it was ready"
    );
    let error = ready(None).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
}

#[test]
fn a_process_1_that_does_not_set_itself_up_refuses_the_namespace() {
    let init = Command::shell("echo no fsopen >&2; exit 1").merge_stderr();
    // Its output not captured, it cannot say so.
    let silent = init.clone().stdout(crate::exec::Stream::Null);
    let expected = [
        "the process 1 of the namespace is not ready: no fsopen",
        "a process ID namespace's process 1 says on its standard output that it is ready",
    ];
    for (init, expected) in [init, silent].into_iter().zip(expected) {
        let thread = std::thread::spawn(move || {
            let mut namespace = match SystemProcesses.mount_namespace() {
                Ok(namespace) => namespace,
                Err(error) => return assert_eq!(error.kind(), io::ErrorKind::PermissionDenied),
            };
            let error = namespace.pid_namespace(&init).unwrap_err();
            assert_eq!(error.to_string(), expected);
            namespace.end().unwrap();
        });
        thread.join().unwrap();
    }
}

/// The calling thread's ID, as `/proc/thread-self` names it.
fn thread_id() -> u32 {
    let link = std::fs::read_link("/proc/thread-self").unwrap();
    link.file_name().unwrap().to_str().unwrap().parse().unwrap()
}

/// The first child of process `pid` once it has one.
fn first_child_soon(pid: u32) -> u32 {
    for _ in 0..500 {
        if let Some(child) = first_child(&RealFiles, pid) {
            return child;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("process {pid} started no child");
}

#[test]
fn the_deepest_child_is_the_process_1_of_another_namespace() {
    let thread = std::thread::spawn(|| {
        let mut namespace = match SystemProcesses.mount_namespace() {
            Ok(namespace) => namespace,
            Err(error) => return assert_eq!(error.kind(), io::ErrorKind::PermissionDenied),
        };
        // A process 1 with a child of its own: the chain stops at it.
        let init = Command::shell("echo ready; sleep 60 & wait");
        namespace.pid_namespace(&init).unwrap();
        let tid = thread_id();
        let init = first_child_soon(tid);
        let sleep = first_child_soon(init);
        assert_ne!(sleep, init);
        assert_eq!(deepest_child(&RealFiles, tid), init);
        // In its own namespace, the chain goes on to the end.
        assert_eq!(deepest_child(&RealFiles, init), sleep);
        namespace.end().unwrap();
    });
    thread.join().unwrap();
}

#[test]
fn a_process_left_in_the_namespace_holds_its_process_1_until_it_is_collected() {
    let thread = std::thread::spawn(|| {
        let mount = match MountNamespace::private() {
            Ok(mount) => mount,
            Err(error) => return assert_eq!(error.kind(), io::ErrorKind::PermissionDenied),
        };
        let mut namespace = Box::new(SystemNamespace {
            mount: Some(mount),
            init: None,
            looks: 3,
        });
        let space = namespace
            .pid_namespace(&Command::shell("echo ready; exec sleep 60"))
            .unwrap();
        let init = first_child_soon(thread_id());
        // A child of this thread in the namespace, which the end kills but
        // nobody collects yet: the process 1 cannot end until it is.
        let mut process = std::process::Command::new("sleep");
        process.arg("60");
        let mut left = space.namespace().spawn_in(|| process.spawn()).unwrap();
        namespace.end().unwrap();
        let proc = PathBuf::from(format!("/proc/{init}"));
        assert!(proc.exists());
        assert_eq!(left.wait().unwrap().signal(), Some(9));
        // Collected later, on a thread of its own.
        for _ in 0..500 {
            if !proc.exists() {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("the process 1 {init} was not collected");
    });
    thread.join().unwrap();
}
