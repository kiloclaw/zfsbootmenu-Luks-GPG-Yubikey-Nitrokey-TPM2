use std::cell::RefCell;

use pretty_assertions::assert_eq;

use super::*;

/// The exit status of a process 1 woken as `script` says, and how many
/// times it collected a process: two ended processes each time it woke.
fn served(script: Vec<io::Result<Woken>>) -> (i32, usize) {
    let script = RefCell::new(script.into_iter());
    let reaped = RefCell::new(0);
    let mut wait = || {
        script
            .borrow_mut()
            .next()
            .unwrap_or_else(|| panic!("woken once more"))
    };
    let mut pending = 0;
    let mut reap = || {
        // Two each time it woke: one signal for two ends.
        if pending == 2 {
            pending = 0;
            return Ok(None);
        }
        pending += 1;
        *reaped.borrow_mut() += 1;
        Ok(Some(Ended { pid: 7, status: 0 }))
    };
    let status = serve(&mut wait, &mut reap);
    (status, reaped.into_inner())
}

#[test]
fn it_collects_the_processes_that_end_until_it_is_asked_to_end() {
    let child = SignalSet::of(&[Signal::Child]);
    for ending in [Signal::Terminate, Signal::Hangup] {
        let script = vec![
            Ok(Woken::Signals(child)),
            Ok(Woken::Signals(child)),
            Ok(Woken::Signals(SignalSet::of(&[Signal::Child, ending]))),
        ];
        assert_eq!(served(script), (0, 6), "{ending:?}");
    }
}

#[test]
fn it_ends_when_what_started_it_left_and_fails_when_it_cannot_wait() {
    let child = SignalSet::of(&[Signal::Child]);
    let left = vec![Ok(Woken::Signals(child)), Ok(Woken::Left)];
    assert_eq!(served(left), (0, 4));
    let failed = vec![Ok(Woken::Signals(child)), Err(io::Error::other("poll"))];
    assert_eq!(served(failed), (1, 2));
}

#[test]
fn it_takes_no_arguments() {
    let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
    let mut io = Io {
        stdout: &mut stdout,
        stderr: &mut stderr,
    };
    assert_eq!(run(&["x".to_owned()], &mut io), USAGE);
    assert_eq!(
        String::from_utf8(stderr).unwrap(),
        "Usage: zbm chroot-init\n"
    );
}
