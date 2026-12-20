#![allow(
    clippy::disallowed_methods,
    reason = "zbm-sys is tested against the kernel itself: real programs, files and time"
)]
#![allow(clippy::unwrap_used, reason = "tests may panic")]

use std::process::Command;
use std::time::{Duration, Instant};

use super::*;
use crate::tests::PROCESSES;

#[test]
#[allow(
    clippy::zombie_processes,
    reason = "wait_any collects the child, which is what the test checks"
)]
fn waiting_for_any_child() {
    let _guard = PROCESSES.lock().unwrap();
    let child = Command::new("sh").args(["-c", "exit 3"]).spawn().unwrap();
    let ended = wait_any().unwrap().unwrap();
    assert_eq!(ended.pid, child.id());
    assert_eq!((ended.status >> 8) & 0xff, 3);
    assert_eq!(wait_any().unwrap(), None);
}

#[test]
#[allow(
    clippy::zombie_processes,
    reason = "try_wait collects the child, which is what the test checks"
)]
fn waiting_for_one_child_without_blocking() {
    let _guard = PROCESSES.lock().unwrap();
    let child = Command::new("sh").args(["-c", "exit 4"]).spawn().unwrap();
    let start = Instant::now();
    let status = loop {
        if let Some(status) = try_wait(child.id()).unwrap() {
            break status;
        }
        assert!(start.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(5));
    };
    assert_eq!((status >> 8) & 0xff, 4);
    // Collected: no longer a child.
    assert!(try_wait(child.id()).is_err());
    assert!(try_wait(0).is_err());

    let mut running = Command::new("sleep").arg("5").spawn().unwrap();
    assert_eq!(try_wait(running.id()).unwrap(), None);
    running.kill().unwrap();
    running.wait().unwrap();
}

#[test]
#[allow(
    clippy::zombie_processes,
    reason = "reap collects the child, which is what the test checks"
)]
fn any_child_that_ended_is_reaped_without_waiting() {
    let _guard = PROCESSES.lock().unwrap();
    assert_eq!(reap().unwrap(), None);
    let child = Command::new("sh").args(["-c", "exit 5"]).spawn().unwrap();
    let start = Instant::now();
    let ended = loop {
        if let Some(ended) = reap().unwrap() {
            break ended;
        }
        assert!(start.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(5));
    };
    assert_eq!(ended.pid, child.id());
    assert_eq!((ended.status >> 8) & 0xff, 5);
    assert_eq!(reap().unwrap(), None);
}
/// The process and session IDs in `/proc/self/stat` of the program that
/// `setup` prepares: `cat`, which prints its own.
fn ids(setup: &ChildSetup) -> std::io::Result<(u32, u32)> {
    let mut command = Command::new("cat");
    command.arg("/proc/self/stat");
    prepare_child(&mut command, setup);
    let output = command.output()?;
    let stat = String::from_utf8(output.stdout).unwrap();
    // The name in parentheses may hold spaces; the fields after it are
    // the state, the parent, the group and the session.
    let (pid, rest) = stat.split_once(" (").unwrap();
    let fields: Vec<&str> = rest.rsplit_once(") ").unwrap().1.split(' ').collect();
    Ok((pid.parse().unwrap(), fields[3].parse().unwrap()))
}

#[test]
fn a_child_starts_a_session_of_its_own_when_asked() {
    let _guard = PROCESSES.lock().unwrap();
    let (pid, session) = ids(&ChildSetup::default()).unwrap();
    assert_ne!(pid, session);
    let new = ChildSetup {
        session: Session::New,
        ..ChildSetup::default()
    };
    let (pid, session) = ids(&new).unwrap();
    assert_eq!(pid, session);
    // Without a terminal as standard input, there is none to control.
    let on_terminal = ChildSetup {
        session: Session::NewOnTerminal,
        ..ChildSetup::default()
    };
    let mut command = Command::new("true");
    command.stdin(std::process::Stdio::null());
    prepare_child(&mut command, &on_terminal);
    let error = command.status().unwrap_err();
    assert_eq!(error.raw_os_error(), Some(25), "{error}"); // ENOTTY
}

#[test]
fn a_child_with_a_root_that_does_not_exist_fails_to_start() {
    let _guard = PROCESSES.lock().unwrap();
    let setup = ChildSetup {
        root: Some(c"/nonexistent/zbm-root".to_owned()),
        ..ChildSetup::default()
    };
    let mut command = Command::new("true");
    prepare_child(&mut command, &setup);
    let error = command.status().unwrap_err();
    // ENOENT for a user too: the path is looked up before the right
    // to change roots is checked.
    assert_eq!(error.raw_os_error(), Some(2), "{error}");
    // Here, in the test's own process, it changes nothing.
    let before = std::env::current_dir().unwrap();
    let error = enter(c"/nonexistent/zbm-root").unwrap_err();
    assert_eq!(error.raw_os_error(), Some(2), "{error}");
    assert_eq!(std::env::current_dir().unwrap(), before);
}

#[test]
fn a_child_with_a_root_starts_in_that_root_s_top_directory() {
    let _guard = PROCESSES.lock().unwrap();
    let setup = ChildSetup {
        root: Some(c"/".to_owned()),
        ..ChildSetup::default()
    };
    let mut command = Command::new("pwd");
    command.current_dir(env!("CARGO_MANIFEST_DIR"));
    prepare_child(&mut command, &setup);
    match command.output() {
        Ok(output) => assert_eq!(output.stdout, b"/\n"),
        // A user may not change roots.
        Err(error) => assert_eq!(error.raw_os_error(), Some(1), "{error}"),
    }
}

#[test]
fn a_descriptor_passed_reaches_that_child_alone() {
    // A test that reaps any child must not collect this one.
    let _guard = PROCESSES.lock().unwrap();
    let file = std::fs::File::open("/dev/null").unwrap();
    let is_open_in_child = |pass: bool| {
        let mut command = std::process::Command::new("/bin/sh");
        let number = if pass {
            pass_fd(&mut command, file.as_fd().try_clone_to_owned().unwrap())
        } else {
            file.as_raw_fd()
        };
        let test = format!("[ -e /proc/self/fd/{number} ]");
        command.args(["-c", &test]).status().unwrap().success()
    };
    assert!(is_open_in_child(true));
    assert!(!is_open_in_child(false));
}

#[test]
fn only_a_child_that_is_set_up_or_unblocks_signals_needs_a_pre_exec() {
    assert!(!needs_pre_exec(&ChildSetup::default(), false));
    assert!(needs_pre_exec(&ChildSetup::default(), true));
    let dying = ChildSetup {
        parent_death_signal: Some(Signal::Kill),
        ..ChildSetup::default()
    };
    assert!(needs_pre_exec(&dying, false));
    let dropping = ChildSetup {
        drop_capabilities: 1,
        ..ChildSetup::default()
    };
    assert!(needs_pre_exec(&dropping, false));
}

#[test]
fn a_child_with_a_parent_death_signal_ends_with_the_thread_that_started_it() {
    let _guard = PROCESSES.lock().unwrap();
    let setup = ChildSetup {
        parent_death_signal: Some(Signal::Kill),
        ..ChildSetup::default()
    };
    let starter = std::thread::spawn(move || {
        let mut command = Command::new("sleep");
        command.arg("30");
        prepare_child(&mut command, &setup);
        command.spawn().unwrap()
    });
    let mut child = starter.join().unwrap();
    let status = child.wait().unwrap();
    assert_eq!(
        std::os::unix::process::ExitStatusExt::signal(&status),
        Some(9)
    );
}

/// The mask of the line of `/proc/self/status` that starts with `key`,
/// as the program `setup` prepares reads it.
fn mask(key: &str, setup: &ChildSetup) -> io::Result<u64> {
    let mut command = Command::new("grep");
    command.args([key, "/proc/self/status"]);
    prepare_child(&mut command, setup);
    let output = command.output()?;
    let line = String::from_utf8(output.stdout).unwrap();
    let hex = line.split_whitespace().nth(1).unwrap();
    Ok(u64::from_str_radix(hex, 16).unwrap())
}

#[test]
fn a_child_gives_up_the_capabilities_of_its_mask_from_every_set() {
    let _guard = PROCESSES.lock().unwrap();
    // `CAP_SYS_ADMIN`.
    let admin = 1 << 21;
    let setup = ChildSetup {
        drop_capabilities: admin,
        ..ChildSetup::default()
    };
    let own = mask("CapEff:", &ChildSetup::default()).unwrap();
    // `CAP_SETPCAP`, which dropping from the bounding set needs.
    if own & (1 << 8) == 0 {
        let error = mask("CapBnd:", &setup).unwrap_err();
        assert_eq!(error.raw_os_error(), Some(1), "{error}"); // EPERM
        return;
    }
    let bounding = mask("CapBnd:", &setup).unwrap();
    let effective = mask("CapEff:", &setup).unwrap();
    assert_eq!(bounding & admin, 0);
    assert_eq!(effective, own & !admin);
    for key in ["CapPrm:", "CapInh:"] {
        assert_eq!(mask(key, &setup).unwrap() & admin, 0, "{key}");
    }
    assert_eq!(mask("CapAmb:", &setup).unwrap(), 0);
}

#[test]
fn a_capability_the_kernel_does_not_know_is_given_up_already() {
    let _guard = PROCESSES.lock().unwrap();
    // `CAP_SYS_ADMIN`, and 63, which no kernel knows yet.
    let admin = 1 << 21;
    let setup = ChildSetup {
        drop_capabilities: admin | 1 << 63,
        ..ChildSetup::default()
    };
    // `CAP_SETPCAP`, which dropping from the bounding set needs.
    if mask("CapEff:", &ChildSetup::default()).unwrap() & (1 << 8) == 0 {
        return;
    }
    assert_eq!(mask("CapBnd:", &setup).unwrap() & admin, 0);
}

/// The mask of the line of the calling thread's status that starts with
/// `key`.
fn own_mask(key: &str) -> u64 {
    let status = std::fs::read_to_string("/proc/thread-self/status").unwrap();
    let line = status.lines().find(|line| line.starts_with(key)).unwrap();
    u64::from_str_radix(line.split_whitespace().nth(1).unwrap(), 16).unwrap()
}

/// The masks of the calling thread's capability sets: bounding,
/// effective, permitted, inheritable and ambient.
fn own_sets() -> [u64; 5] {
    ["CapBnd:", "CapEff:", "CapPrm:", "CapInh:", "CapAmb:"].map(own_mask)
}

/// Puts `CAP_SYS_ADMIN` and `CAP_CHOWN` in the calling thread's
/// inheritable and ambient sets, where it may; whether they are in the
/// ambient set then.
fn raise_ambient() -> bool {
    use rustix::thread::CapabilitySet;
    let raised = [CapabilitySet::SYS_ADMIN, CapabilitySet::CHOWN];
    let Ok(mut sets) = rustix::thread::capabilities(None) else {
        return false;
    };
    sets.inheritable |= raised[0] | raised[1];
    rustix::thread::set_capabilities(None, sets).is_ok()
        && raised
            .into_iter()
            .all(|set| rustix::thread::configure_capability_in_ambient_set(set, true).is_ok())
}

#[test]
fn capabilities_are_given_up_by_the_calling_thread_alone() {
    let before = own_sets();
    let admin = 1 << 21;
    let thread = std::thread::spawn(move || {
        start_session(Session::Inherit).unwrap();
        drop_capabilities(0).unwrap();
        assert_eq!(own_sets(), before);
        // `CAP_CHOWN` is not given up, so only emptying the ambient set
        // takes it from there.
        let ambient = raise_ambient();
        let raised = own_sets();
        assert_eq!(raised[4] & (admin | 1) == admin | 1, ambient);
        match drop_capabilities(admin) {
            Ok(()) => {
                let [bounding, effective, permitted, inheritable, ambient] = own_sets();
                assert_eq!(bounding, raised[0] & !admin);
                assert_eq!(effective, raised[1] & !admin);
                assert_eq!(permitted, raised[2] & !admin);
                assert_eq!(inheritable, raised[3] & !admin);
                assert_eq!(ambient, 0);
            }
            // Without `CAP_SETPCAP`.
            Err(error) => assert_eq!(error.raw_os_error(), Some(1), "{error}"),
        }
    });
    thread.join().unwrap();
    assert_eq!(own_sets(), before);
}

#[test]
fn only_a_terminal_can_be_taken_back() {
    let file = std::fs::File::open("/dev/null").unwrap();
    let error = take_terminal(&file).unwrap_err();
    assert_eq!(error.raw_os_error(), Some(25), "{error}"); // ENOTTY
}
