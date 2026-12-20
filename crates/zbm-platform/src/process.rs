//! Processes: the runtime's own process ID, signals to other processes,
//! and the namespaces a chroot runs in.
//!
//! A second menu takes over from the first by signalling it and ending its
//! deepest child (see "Concurrent instances and takeover" in
//! `crates/DESIGN.md`); [`Processes`] sends the signals, and [`first_child`]
//! finds the children through `/proc`. The deepest child is no deeper than
//! the first process of another process ID namespace, such as a chroot's
//! process 1, whose end ends every process of the namespace.
//!
//! A chroot's mounts are made in a mount namespace of the calling thread's
//! own ([`ChrootNamespace`]), and its programs can run in a process ID
//! namespace of their own ([`PidSpace`]).

use std::io;
use std::os::fd::OwnedFd;
use std::path::PathBuf;
use std::process::{Child, Stdio};
use std::sync::Arc;
use std::time::Duration;

pub use zbm_sys::Signal;
use zbm_sys::namespace::{MountNamespace, PidNamespace};

use crate::exec::Command;
use crate::files::Files;

/// The process and signals.
pub trait Processes: Send + Sync {
    /// The ID of this process (`$$`).
    fn id(&self) -> u32;

    /// Sends `signal` to the process `pid` (`kill -SIG pid`).
    ///
    /// # Errors
    ///
    /// When the signal cannot be sent, as `kill` fails.
    fn signal(&self, pid: u32, signal: Signal) -> io::Result<()>;

    /// Moves the calling thread into a mount namespace of its own, whose
    /// mounts reach no other namespace and receive none, until the
    /// namespace returned ends. Only the system's processes do; the
    /// others refuse.
    ///
    /// # Errors
    ///
    /// When the namespace cannot be made; `Unsupported` where there is
    /// none.
    fn mount_namespace(&self) -> io::Result<Box<dyn ChrootNamespace + '_>> {
        Err(io::ErrorKind::Unsupported.into())
    }

    /// Checks that the calling thread can make a mount namespace and, when
    /// `pids` holds, a process ID namespace, by making each and leaving it
    /// at once: before anything is asked or mounted for a chroot.
    ///
    /// # Errors
    ///
    /// The error of the first that cannot be made; `Unsupported` where
    /// there is none.
    fn probe_namespaces(&self, pids: bool) -> io::Result<()> {
        let _ = pids;
        Err(io::ErrorKind::Unsupported.into())
    }

    /// Whether the calling thread is in the mount namespace it was in
    /// before any chroot: false once it could not go back from one
    /// ([`ChrootNamespace::end`], or a drop), or when the thread that
    /// started it could not ([`spawn_traced`](crate::event::spawn_traced)).
    /// That is kept by the thread, not read from `/proc`, which the
    /// namespace it stays in may have changed. Processes that make no
    /// namespaces are always in theirs.
    fn in_initial_mount_namespace(&self) -> bool {
        true
    }
}

/// A mount namespace the calling thread is in, for a chroot's mounts; the
/// thread goes back to the one it was in at [`end`](ChrootNamespace::end),
/// or when this is dropped, which logs a failure. Not `Send`: it is the
/// thread's.
pub trait ChrootNamespace {
    /// Makes a process ID namespace whose process 1 is `init`, started in
    /// this mount namespace, which runs until the namespace ends. A
    /// program started with the namespace returned
    /// ([`Command::pid_namespace`]) runs in it. The standard input of
    /// `init` is a pipe whose other end this holds, and no one writes: it
    /// reads end of file once this ended, or this process did, which is
    /// how `init` tells that it was left before its parent death signal
    /// ([`Command::parent_death_signal`]) could reach it. `init` captures
    /// its standard output, and the first line it writes there, within
    /// about ten seconds, reads `ready` once it is set up, as `zbm
    /// chroot-init` writes it; this returns then.
    ///
    /// # Errors
    ///
    /// When the namespace cannot be made, `init` cannot be started or
    /// says something else first, which is why it did not set itself up,
    /// or ends or says nothing in time, or this namespace has one already.
    fn pid_namespace(&mut self, init: &Command) -> io::Result<PidSpace>;

    /// Ends the process ID namespace, if one was made, killing its
    /// process 1 and with it every process in it, then moves the calling
    /// thread back. A process 1 that does not end within about ten
    /// seconds, as when a process of the namespace waits on a suspended
    /// pool, is left behind with a warning, and collected once it ends.
    ///
    /// # Errors
    ///
    /// When the thread cannot go back; it then stays in this namespace.
    fn end(self: Box<Self>) -> io::Result<()>;
}

/// A process ID namespace made for a chroot, which programs can be started
/// in ([`Command::pid_namespace`]) by the thread that made it, so that they
/// share its mount namespace; another thread's start is refused with
/// `InvalidInput`. Its clones name the same namespace, and two are equal
/// when they are clones.
#[derive(Clone, Debug)]
pub struct PidSpace(Arc<PidNamespace>);

impl PidSpace {
    /// The namespace, which a program is started in.
    pub(crate) fn namespace(&self) -> &PidNamespace {
        &self.0
    }
}

impl From<OwnedFd> for PidSpace {
    /// The process ID namespace that `fd` names, a link of a `ns`
    /// directory of `/proc`.
    fn from(fd: OwnedFd) -> PidSpace {
        PidSpace(Arc::new(PidNamespace::from(fd)))
    }
}

impl PartialEq for PidSpace {
    fn eq(&self, other: &PidSpace) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for PidSpace {}

/// Whether this process leads its process group, as the first process of a
/// service or of a shell's job does. Such a process cannot start a session
/// of its own (`setsid` fails), so the `setsid` program then runs its
/// program in a child that can.
pub fn is_process_group_leader() -> bool {
    rustix::process::getpgrp() == rustix::process::getpid()
}

/// The real processes.
#[derive(Clone, Copy, Debug, Default)]
pub struct SystemProcesses;

impl Processes for SystemProcesses {
    fn id(&self) -> u32 {
        std::process::id()
    }

    fn signal(&self, pid: u32, signal: Signal) -> io::Result<()> {
        zbm_sys::send_signal(pid, signal)
    }

    fn mount_namespace(&self) -> io::Result<Box<dyn ChrootNamespace + '_>> {
        Ok(Box::new(SystemNamespace {
            mount: Some(MountNamespace::private()?),
            init: None,
            looks: LOOKS,
        }))
    }

    fn probe_namespaces(&self, pids: bool) -> io::Result<()> {
        zbm_sys::namespace::probe(pids)
    }

    fn in_initial_mount_namespace(&self) -> bool {
        !MountNamespace::is_stranded()
    }
}

/// How many times the end of a chroot's namespaces looks whether their
/// process 1 ended, and how long apart: about ten seconds in all.
const LOOKS: u32 = 1000;
const LOOK_PAUSE: Duration = Duration::from_millis(10);

/// The real namespaces of a chroot: the mount namespace, the process 1 of
/// the process ID namespace once one is made, and how many times its end
/// looks whether that ended ([`LOOKS`]).
struct SystemNamespace {
    mount: Option<MountNamespace>,
    init: Option<Init>,
    looks: u32,
}

/// The process 1 of a chroot's process ID namespace, and the write end of
/// the pipe that is its standard input.
struct Init {
    child: Child,
    _pipe: io::PipeWriter,
}

/// A namespace's process 1, as the end of the namespace stops it.
trait Stop {
    /// Kills it (`SIGKILL`).
    fn kill(&mut self);

    /// Whether it ended, which collects it, without waiting.
    fn has_ended(&mut self) -> bool;
}

impl Stop for Init {
    fn kill(&mut self) {
        let _ = self.child.kill();
    }

    fn has_ended(&mut self) -> bool {
        // An error is a process collected already.
        !matches!(self.child.try_wait(), Ok(None))
    }
}

/// Ends a chroot's namespaces in their order: kills their process 1,
/// `init`, whose end takes every other process of its namespace, and
/// looks up to `looks` times, with a `pause` before each look after the
/// first, whether it ended; then moves the thread `back`. The kernel
/// ends a process 1 only once every process of its namespace has ended
/// and been collected, so one that cannot end, as a process waiting on a
/// suspended pool, holds it: a process 1 that did not end in time is
/// handed to `later`, which collects it once it ends, after the thread is
/// back, with a warning that the namespace and the pool it uses stay
/// busy until then. The result of the return.
fn end_in_order<S: Stop>(
    init: Option<S>,
    looks: u32,
    pause: &mut dyn FnMut(),
    back: impl FnOnce() -> io::Result<()>,
    later: impl FnOnce(S),
) -> io::Result<()> {
    let stuck = init.and_then(|mut init| {
        init.kill();
        for look in 0..looks {
            if look > 0 {
                pause();
            }
            if init.has_ended() {
                return None;
            }
        }
        Some(init)
    });
    let back = back();
    if let Some(init) = stuck {
        zbm_trace::warn!(
            "a process of the chroot does not end: its namespaces stay, and so does \
             every pool it uses, until it does"
        );
        later(init);
    }
    back
}

/// Collects `init` once it ended, on a thread of its own, which logs it.
fn collect_later(mut init: Init) {
    let collect = move || {
        let _ = init.child.wait();
        zbm_trace::info!("the process 1 of a chroot ended at last");
    };
    if let Err(error) = crate::event::spawn_traced("chroot-init", collect) {
        zbm_trace::error!("cannot collect the process 1 of a chroot later: {error}"; %error);
    }
}

impl SystemNamespace {
    /// Ends the namespaces in their order ([`end_in_order`]), logging a
    /// failed return.
    #[allow(
        clippy::disallowed_methods,
        reason = "the kernel ends a namespace's processes in its own time"
    )]
    fn finish(&mut self) -> io::Result<()> {
        let mount = self.mount.take();
        let back = || match mount {
            Some(mount) => mount.end().inspect_err(|error| {
                zbm_trace::error!(
                    "cannot go back to ZFSBootMenu's mount namespace: {error}"; %error
                );
            }),
            None => Ok(()),
        };
        let mut pause = || std::thread::sleep(LOOK_PAUSE);
        end_in_order(
            self.init.take(),
            self.looks,
            &mut pause,
            back,
            collect_later,
        )
    }
}

/// The most a namespace's process 1 says before its first line ends.
const SAID: usize = 256;

/// Waits until the process 1 of a namespace, whose standard output is
/// `output`, says that it is set up: its first line reads `ready`. Waits
/// [`LOOKS`] times [`LOOK_PAUSE`] at most for each word.
///
/// # Errors
///
/// `InvalidInput` when its standard output is not captured; what it said
/// instead, which is why it did not set itself up; or that it ended, or
/// said nothing in time (`TimedOut`).
fn ready(output: Option<io::PipeReader>) -> io::Result<()> {
    use std::io::Read as _;
    let Some(mut output) = output else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "a process ID namespace's process 1 says on its standard output that it is ready",
        ));
    };
    let mut said = Vec::new();
    let mut idle = 0;
    while !said.contains(&b'\n') && said.len() < SAID {
        if !zbm_sys::wait_readable(&output, Some(LOOK_PAUSE))? {
            idle += 1;
            if idle == LOOKS {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "the process 1 of the namespace is not ready in time",
                ));
            }
            continue;
        }
        let mut buffer = [0; 64];
        match output.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => said.extend(buffer.iter().take(read)),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    let said = String::from_utf8_lossy(&said);
    let line: String = said
        .lines()
        .next()
        .unwrap_or_default()
        .chars()
        .filter(|c| !c.is_control())
        .collect();
    match line.trim() {
        "ready" => Ok(()),
        "" => Err(io::Error::other(
            "the process 1 of the namespace ended before it was ready",
        )),
        why => Err(io::Error::other(format!(
            "the process 1 of the namespace is not ready: {why}"
        ))),
    }
}

impl ChrootNamespace for SystemNamespace {
    fn pid_namespace(&mut self, init: &Command) -> io::Result<PidSpace> {
        if self.init.is_some() || init.get_pid_namespace().is_some() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "a process ID namespace has one process 1",
            ));
        }
        let (stdin, pipe) = io::pipe()?;
        // Kept as soon as it runs, so that it is killed whatever fails
        // after the fork, its own set-up among the rest.
        let (namespace, output) = PidNamespace::create_with(|| {
            let (child, output) = crate::exec::start(init, Stdio::from(stdin))?;
            self.init = Some(Init { child, _pipe: pipe });
            Ok(output)
        })?;
        ready(output)?;
        Ok(PidSpace(Arc::new(namespace)))
    }

    fn end(mut self: Box<Self>) -> io::Result<()> {
        self.finish()
    }
}

impl Drop for SystemNamespace {
    fn drop(&mut self) {
        let _ = self.finish();
    }
}

/// The first child of process `pid`, as the legacy code reads it from
/// `/proc/<pid>/task/<pid>/children`.
pub fn first_child(files: &dyn Files, pid: u32) -> Option<u32> {
    let path = PathBuf::from(format!("/proc/{pid}/task/{pid}/children"));
    let children = files.read_to_string(&path).ok()?;
    children.split_whitespace().next()?.parse().ok()
}

/// The process ID namespace of process `pid`, as `/proc/<pid>/ns/pid`
/// names it.
fn pid_namespace_of(files: &dyn Files, pid: u32) -> Option<PathBuf> {
    files
        .read_link(&PathBuf::from(format!("/proc/{pid}/ns/pid")))
        .ok()
}

/// The last process in the chain of first children below `pid`, or `pid`
/// itself if it has none: the process that blocks a running menu, which a
/// takeover ends. The chain stops at the first child in another process
/// ID namespace than `pid`, as a chroot's process 1 is: its end ends every
/// process of the namespace, among them the chroot's shell, which is a
/// child of `pid` but not the first.
pub fn deepest_child(files: &dyn Files, pid: u32) -> u32 {
    let namespace = pid_namespace_of(files, pid);
    let mut current = pid;
    // A chain cannot be longer than the number of processes; the limit only
    // guards against a cycle in a broken /proc.
    for _ in 0..4096 {
        let Some(child) = first_child(files, current) else {
            break;
        };
        current = child;
        if namespace.is_some() && pid_namespace_of(files, child) != namespace {
            break;
        }
    }
    current
}

#[cfg(test)]
mod tests;
