//! `zbm chroot-init`: the process 1 of a chroot's process ID namespace
//! ([`zbm_app::chroot`]), which the chroot's namespaces start in its mount
//! namespace, killed when the thread that starts it ends.
//!
//! It gives itself an empty, read-only root that is mounted nowhere, and
//! gives up every capability, so that the chroot's programs find none of
//! ZFSBootMenu's files or directories through `/proc/1`. It stays
//! dumpable (`zbm`'s `main` leaves it so), so that they may still look at
//! its root without `CAP_SYS_PTRACE`, as `ischroot` does to tell that it
//! runs in a chroot. Once set up, it writes `ready` on its standard
//! output, which its standard error shares, so that what started it knows
//! that it runs, or why it does not. Then it collects the processes that
//! end in the namespace, as a process 1 must, until `SIGTERM` or `SIGHUP`
//! (a takeover sends `SIGTERM`), or the end of file on its standard
//! input: a pipe whose other end the chroot's namespaces hold while the
//! chroot is open. Its end ends every process of the namespace.
//!
//! The signals it reads are blocked: a namespace's process 1 receives
//! from inside the namespace only the signals it handles or blocks, so a
//! `kill -9 1` in the chroot does nothing.

use std::io;
use std::os::fd::{AsFd as _, BorrowedFd};
use std::time::Duration;

use zbm_sys::sandbox::Confinement;
use zbm_sys::{Ended, Signal, SignalSet, Signals};

use crate::{Io, USAGE};

/// The signals it reads: a child's end, and the requests to end.
const READ: SignalSet = SignalSet::of(&[Signal::Child, Signal::Hangup, Signal::Terminate]);

/// The signals that end it.
const ENDING: SignalSet = SignalSet::of(&[Signal::Hangup, Signal::Terminate]);

/// What woke the process 1.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Woken {
    /// The signals read.
    Signals(SignalSet),
    /// The other end of its standard input closed: what started it ended.
    Left,
}

/// `zbm chroot-init`.
pub(crate) fn run(args: &[String], io: &mut Io) -> i32 {
    if !args.is_empty() {
        let _ = writeln!(io.stderr, "Usage: zbm chroot-init");
        return USAGE;
    }
    let refused = |io: &mut Io, why: &dyn std::fmt::Display| {
        let _ = writeln!(io.stderr, "zbm chroot-init: {why}");
        1
    };
    // Before anything else, so that none is lost.
    let signals = match Signals::block(READ) {
        Ok(signals) => signals,
        Err(error) => return refused(io, &error),
    };
    let stdin = io::stdin();
    // Left already, before its parent death signal was set: it would not
    // come.
    if zbm_sys::wait_readable(&stdin, Some(Duration::ZERO)).unwrap_or(true) {
        return 0;
    }
    if std::process::id() != 1 {
        return refused(io, &"not the process 1 of a namespace");
    }
    if let Err(error) = become_init() {
        return refused(io, &error);
    }
    // What started it waits for this line, on the pipe its standard
    // output and error share, before it starts anything else in the
    // namespace; a refusal above is the first line instead.
    if writeln!(io.stdout, "ready")
        .and_then(|()| io.stdout.flush())
        .is_err()
    {
        return 1;
    }
    let mut wait = || woken(&signals, stdin.as_fd());
    serve(&mut wait, &mut zbm_sys::reap)
}

/// Gives this process an empty, read-only root mounted nowhere, then gives
/// up every capability, and the right to gain any (`no_new_privs`).
fn become_init() -> io::Result<()> {
    zbm_sys::namespace::enter_detached_empty_root()?;
    let nothing = Confinement {
        capabilities: Some(Vec::new()),
        ..Confinement::default()
    };
    zbm_sys::sandbox::confine(&nothing).map(|_| ())
}

/// Waits until one of `signals` comes or `stdin` reads end of file, and
/// says which; the signals first.
///
/// # Errors
///
/// When `poll` fails, or the signals cannot be read.
fn woken(signals: &Signals, stdin: BorrowedFd<'_>) -> io::Result<Woken> {
    match zbm_sys::console::first_readable(&[signals.as_fd(), stdin], None)? {
        Some(0) => Ok(Woken::Signals(signals.take()?)),
        _ => Ok(Woken::Left),
    }
}

/// Collects, with `reap`, every process that ended each time `wait`
/// returns, as one signal can stand for several ends; until `wait` gives
/// a signal of [`ENDING`] or says that what started it left, which exits
/// 0, or fails, which exits 1.
fn serve(
    wait: &mut dyn FnMut() -> io::Result<Woken>,
    reap: &mut dyn FnMut() -> io::Result<Option<Ended>>,
) -> i32 {
    loop {
        let Ok(woken) = wait() else {
            return 1;
        };
        while let Ok(Some(_)) = reap() {}
        match woken {
            Woken::Signals(set) if !set.iter().any(|signal| ENDING.contains(signal)) => {}
            Woken::Signals(_) | Woken::Left => return 0,
        }
    }
}

#[cfg(test)]
mod tests;
