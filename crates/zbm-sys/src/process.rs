//! Starting child processes in a session of their own, with the default
//! action of some signals; waiting for them, as process 1 does: any child,
//! so that orphans are reaped too, or one child without blocking; and
//! taking the terminal back from a child that left it to its own process
//! group.

use std::ffi::{CStr, CString, c_int};
use std::io;
use std::os::fd::{AsFd, AsRawFd as _, OwnedFd};

use rustix::io::Errno;
use rustix::ioctl::{IntegerSetter, Opcode, ioctl};
use rustix::process::{Pid, WaitOptions, getpgrp, setsid};
use rustix::termios::{tcgetpgrp, tcsetpgrp};

use super::{SIG_DFL, SIG_ERR, SIG_IGN, Signal, signal};

/// `TIOCSCTTY`: makes a terminal the controlling terminal of the session,
/// as `asm-generic/ioctls.h` numbers it for x86, Arm and RISC-V.
/// `rustix`'s `ioctl_tiocsctty` passes 0, which does not take the terminal
/// from another session; `setsid -c` passes 1.
const TIOCSCTTY: Opcode = 0x540E;

/// The session a child process runs in.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Session {
    /// This process's.
    #[default]
    Inherit,
    /// One of its own, without a controlling terminal (`setsid`).
    New,
    /// One of its own, whose controlling terminal is the child's standard
    /// input (`setsid -c`), taken from another session that has it.
    NewOnTerminal,
}

/// What a child process does between `fork` and `exec`.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ChildSetup {
    /// The signals the program starts with the default action of, as
    /// `trap - SIG` before `exec` does, whatever this process does with
    /// them.
    pub default_signals: Vec<Signal>,
    /// The session it runs in.
    pub session: Session,
    /// The directory it runs with as its root (`chroot`), its working
    /// directory that root's `/`; made before `fork`, so that the child
    /// allocates nothing for it.
    pub root: Option<CString>,
    /// The signal it gets when the thread that started it ends
    /// (`PR_SET_PDEATHSIG`), set before anything else.
    pub parent_death_signal: Option<Signal>,
    /// The capabilities it gives up, as a mask of their numbers' bits:
    /// they leave its bounding set, then its effective, permitted and
    /// inheritable sets, and its ambient set is emptied. That is done
    /// after the root is entered, which needs `CAP_SYS_CHROOT`; dropping
    /// from the bounding set needs `CAP_SETPCAP`. 0 gives up nothing.
    pub drop_capabilities: u64,
}

/// Has the program that `process` starts set up as `setup` says, with no
/// signal blocked: the signals this process reads from a
/// [`Signals`](crate::Signals) reach it as usual. Starting a session fails
/// when the child leads a process group, which a child that `spawn` forks
/// never does; `exec` without a fork needs a process that leads none.
pub fn prepare_child(process: &mut std::process::Command, setup: &ChildSetup) {
    use std::os::unix::process::CommandExt;
    let unblock = super::signals::is_blocking_any();
    if !needs_pre_exec(setup, unblock) {
        return;
    }
    let numbers: Vec<c_int> = setup
        .default_signals
        .iter()
        .map(|signal| signal.number())
        .collect();
    let session = setup.session;
    let root = setup.root.clone();
    let death = setup
        .parent_death_signal
        .and_then(|signal| rustix::process::Signal::from_named_raw(signal.number()));
    let dropped = setup.drop_capabilities;
    let prepare = move || {
        // Only when asked for: a child of a confined process may not be
        // allowed this `prctl`.
        if death.is_some() {
            rustix::process::set_parent_process_death_signal(death)?;
        }
        if unblock && super::signals::unblock_all() != 0 {
            return Err(io::Error::last_os_error());
        }
        for &number in &numbers {
            // SAFETY: `SIG_DFL` is a valid disposition, and `signal` is
            // async-signal-safe.
            if unsafe { signal(number, SIG_DFL) } == SIG_ERR {
                return Err(io::Error::last_os_error());
            }
        }
        start_session(session)?;
        root.as_deref().map(enter).transpose()?;
        drop_capabilities(dropped)
    };
    // SAFETY: the closure runs between `fork` and `exec`, where only
    // async-signal-safe functions may be called: it calls
    // `pthread_sigmask`, `signal`, and the `prctl`, `setsid`, `ioctl`,
    // `chroot`, `chdir`, `capget` and `capset` system calls, reads
    // `errno`, and allocates nothing: the root's path, the signal and the
    // mask were made before `fork`, and the capability sets are read onto
    // the stack.
    unsafe {
        process.pre_exec(prepare);
    }
}

/// Whether a child set up as `setup` needs anything done between `fork`
/// and `exec`, with the signals unblocked when `unblock` holds; a child
/// that needs nothing is started without a `pre_exec` closure, which lets
/// the standard library start it with `posix_spawn`.
fn needs_pre_exec(setup: &ChildSetup, unblock: bool) -> bool {
    *setup != ChildSetup::default() || unblock
}

/// Starts the session `session` says, in the calling process; nothing for
/// [`Session::Inherit`]. Allocates nothing.
fn start_session(session: Session) -> io::Result<()> {
    if session != Session::Inherit {
        setsid()?;
    }
    if session == Session::NewOnTerminal {
        // 1: taken from another session that has it, as `setsid -c` does.
        // SAFETY: `TIOCSCTTY` takes its argument by value; the kernel reads
        // nothing from this process's memory.
        unsafe {
            ioctl(
                rustix::stdio::stdin(),
                IntegerSetter::<TIOCSCTTY>::new_usize(1),
            )
        }?;
    }
    Ok(())
}

/// Makes `root` the root directory of this process (`chroot`), and its
/// top its working directory: a working directory outside the root would
/// leave a way out of it. Allocates nothing.
fn enter(root: &CStr) -> io::Result<()> {
    Ok(rustix::process::chroot(root).and_then(|()| rustix::process::chdir(c"/"))?)
}

/// Gives up the capabilities whose bits `mask` holds, in the calling
/// thread: from the bounding set first, which needs `CAP_SETPCAP`, then
/// from the effective, permitted and inheritable sets; the ambient set is
/// emptied. Nothing changes for a mask of 0. A capability the kernel
/// does not know, as `CAP_BPF` before Linux 5.8, is one nothing can hold:
/// the bounding set refuses it with `EINVAL`, which is no failure here.
/// Allocates nothing.
fn drop_capabilities(mask: u64) -> io::Result<()> {
    use rustix::thread::{CapabilitySet, CapabilitySets};
    if mask == 0 {
        return Ok(());
    }
    for number in (0..u64::BITS).filter(|number| mask & (1 << number) != 0) {
        match rustix::thread::remove_capability_from_bounding_set(CapabilitySet::from_bits_retain(
            1 << number,
        )) {
            Ok(()) | Err(Errno::INVAL) => {}
            Err(error) => return Err(error.into()),
        }
    }
    let sets = rustix::thread::capabilities(None)?;
    let kept = !CapabilitySet::from_bits_retain(mask);
    rustix::thread::set_capabilities(
        None,
        CapabilitySets {
            effective: sets.effective & kept,
            permitted: sets.permitted & kept,
            inheritable: sets.inheritable & kept,
        },
    )?;
    rustix::thread::clear_ambient_capability_set()?;
    Ok(())
}

/// Has the program that `process` starts keep `fd`, a copy of a
/// descriptor this process holds, at the number it has here, which this
/// returns for its arguments or environment
/// ([`Connection::inherited`](crate::socket::Connection::inherited)).
/// Only that program gets it: `fd` stays closed on `exec` here, and the
/// child clears that for itself between `fork` and `exec`.
pub fn pass_fd(process: &mut std::process::Command, fd: OwnedFd) -> i32 {
    use std::os::unix::process::CommandExt;
    let number = fd.as_raw_fd();
    let keep = move || {
        rustix::io::fcntl_setfd(&fd, rustix::io::FdFlags::empty())?;
        Ok(())
    };
    // SAFETY: the closure runs between `fork` and `exec`, where only
    // async-signal-safe functions may be called: it makes one `fcntl`
    // system call, and allocates nothing.
    unsafe {
        process.pre_exec(keep);
    }
    number
}

/// The file this process was started with at `number` ([`pass_fd`]),
/// when it is open on `path`, as `/proc/self/fd` names it; closed on
/// `exec` from now on. Each number is taken once.
///
/// # Errors
///
/// When `number` is a standard stream, was taken before, or is not open
/// on `path`.
#[allow(
    clippy::disallowed_methods,
    reason = "what a descriptor is open on, read from /proc, not a file read"
)]
pub fn inherited_file(number: i32, path: &std::path::Path) -> io::Result<std::fs::File> {
    use std::os::fd::FromRawFd as _;
    static TAKEN: std::sync::Mutex<Vec<i32>> = std::sync::Mutex::new(Vec::new());
    let refused =
        |why: &str| io::Error::new(io::ErrorKind::InvalidInput, format!("{why}: {number}"));
    if number <= 2 {
        return Err(refused("a standard stream"));
    }
    let mut taken = TAKEN
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if taken.contains(&number) {
        return Err(refused("a descriptor taken before"));
    }
    let link = std::fs::read_link(format!("/proc/self/fd/{number}"))?;
    if link != path {
        return Err(refused(&format!("not {}", path.display())));
    }
    taken.push(number);
    // SAFETY: the kernel says `number` is open on `path`, and this process
    // takes it once: nothing else in it owns a file it was started with.
    let file = unsafe { std::fs::File::from_raw_fd(number) };
    rustix::io::fcntl_setfd(&file, rustix::io::FdFlags::CLOEXEC)?;
    Ok(file)
}

/// `SIGTTOU`, which the kernel sends a process of a background group that
/// sets the terminal's foreground group (the same on x86 and Arm).
const SIGTTOU: c_int = 22;

/// How a child process ended, as `waitpid` reports it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Ended {
    /// The process ID.
    pub pid: u32,
    /// The raw wait status.
    pub status: i32,
}

/// Waits for any child of this process to end, as process 1 must, so that
/// orphans are reaped too. Returns `None` when the process has no children.
///
/// # Errors
///
/// When `waitpid` fails other than by a signal or for lack of children.
pub fn wait_any() -> io::Result<Option<Ended>> {
    loop {
        match rustix::process::wait(WaitOptions::empty()) {
            Ok(ended) => return Ok(ended.map(ended_of)),
            Err(Errno::CHILD) => return Ok(None),
            Err(Errno::INTR) => {}
            Err(error) => return Err(error.into()),
        }
    }
}

/// A child of this process that ended, which this collects, without
/// waiting: `None` when none ended, or there are no children.
///
/// # Errors
///
/// When `waitpid` fails other than by a signal or for lack of children.
pub fn reap() -> io::Result<Option<Ended>> {
    loop {
        match rustix::process::wait(WaitOptions::NOHANG) {
            Ok(ended) => return Ok(ended.map(ended_of)),
            Err(Errno::CHILD) => return Ok(None),
            Err(Errno::INTR) => {}
            Err(error) => return Err(error.into()),
        }
    }
}

/// The raw wait status of the child `pid` if it ended, which collects it;
/// `None` while it runs. Does not block.
///
/// # Errors
///
/// When `pid` is not a child of this process (`ECHILD`), or was collected
/// already.
pub fn try_wait(pid: u32) -> io::Result<Option<i32>> {
    // 0 and negative values would wait for process groups.
    let pid = i32::try_from(pid)
        .ok()
        .and_then(Pid::from_raw)
        .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
    loop {
        match rustix::process::waitpid(Some(pid), WaitOptions::NOHANG) {
            Ok(ended) => return Ok(ended.map(|ended| ended_of(ended).status)),
            Err(Errno::INTR) => {}
            Err(error) => return Err(error.into()),
        }
    }
}

/// What `waitpid` returned, as an [`Ended`].
fn ended_of((pid, status): (Pid, rustix::process::WaitStatus)) -> Ended {
    Ended {
        pid: pid.as_raw_nonzero().get().unsigned_abs(),
        status: status.as_raw(),
    }
}

/// Makes this process's group the foreground group of the terminal open
/// as `fd` again, as a shell does when a job ends. A shell that leads a
/// process group of its own, such as brush, and ends without giving the
/// terminal back leaves its dead group in the foreground: this process
/// then cannot read the terminal, nor set its modes. Nothing changes when
/// the group is in the foreground already.
///
/// # Errors
///
/// When `fd` is not this process's controlling terminal.
pub fn take_terminal(fd: impl AsFd) -> io::Result<()> {
    let group = getpgrp();
    if tcgetpgrp(&fd)? == group {
        return Ok(());
    }
    // From a background group, setting the foreground group raises
    // SIGTTOU, which would stop this process.
    // SAFETY: `signal` gets `SIG_IGN`, then the disposition it returned,
    // which was installed before and is therefore valid.
    let previous = unsafe { signal(SIGTTOU, SIG_IGN) };
    let result = tcsetpgrp(&fd, group);
    if previous != SIG_ERR {
        // SAFETY: as above.
        unsafe { signal(SIGTTOU, previous) };
    }
    Ok(result?)
}

#[cfg(test)]
mod tests;
