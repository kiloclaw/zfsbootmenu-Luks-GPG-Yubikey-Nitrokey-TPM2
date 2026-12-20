//! Processes: the runtime's own process ID, signals to other processes,
//! and the namespaces a chroot runs in.
//!
//! A second menu takes over from the first by signalling it and ending its
//! deepest child (see "Concurrent instances and takeover" in
//! `crates/DESIGN.md`); [`Processes`] sends the signals, and [`first_child`]
//! finds the children through `/proc`.
//!
//! A chroot's mounts are made in a mount namespace of the calling thread's
//! own ([`ChrootNamespace`]), and its programs can run in a process ID
//! namespace of their own ([`PidSpace`]).

use std::io;
use std::os::fd::OwnedFd;
use std::path::PathBuf;
use std::sync::Arc;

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
    /// Makes a process ID namespace whose process 1 is `init`, which runs
    /// until the namespace ends. A program started with the namespace
    /// returned ([`Command::pid_namespace`]) runs in it.
    ///
    /// # Errors
    ///
    /// When the namespace cannot be made, `init` cannot be started, or
    /// this namespace has one already.
    fn pid_namespace(&mut self, init: &Command) -> io::Result<PidSpace>;

    /// Ends the process ID namespace, if one was made, killing its
    /// process 1 and with it every process in it, then moves the calling
    /// thread back.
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
        }))
    }

    fn probe_namespaces(&self, pids: bool) -> io::Result<()> {
        zbm_sys::namespace::probe(pids)
    }

    fn in_initial_mount_namespace(&self) -> bool {
        !MountNamespace::is_stranded()
    }
}

/// The real namespaces of a chroot: the mount namespace, and the process 1
/// of the process ID namespace once one is made.
struct SystemNamespace {
    mount: Option<MountNamespace>,
    init: Option<std::process::Child>,
}

impl SystemNamespace {
    /// Kills and collects the process 1, then moves the thread back,
    /// logging a failure.
    fn finish(&mut self) -> io::Result<()> {
        if let Some(mut init) = self.init.take() {
            let _ = init.kill();
            let _ = init.wait();
        }
        let Some(mount) = self.mount.take() else {
            return Ok(());
        };
        mount.end().inspect_err(|error| {
            zbm_trace::error!("cannot go back to ZFSBootMenu's mount namespace: {error}"; %error);
        })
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
        // Kept as soon as it runs, so that it is killed whatever fails
        // after the fork.
        let (namespace, ()) = PidNamespace::create_with(|| {
            self.init = Some(crate::exec::start(init)?);
            Ok(())
        })?;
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

/// The last process in the chain of first children below `pid`, or `pid`
/// itself if it has none: the process that blocks a running menu, which a
/// takeover ends.
pub fn deepest_child(files: &dyn Files, pid: u32) -> u32 {
    let mut current = pid;
    // A chain cannot be longer than the number of processes; the limit only
    // guards against a cycle in a broken /proc.
    for _ in 0..4096 {
        match first_child(files, current) {
            Some(child) => current = child,
            None => break,
        }
    }
    current
}

#[cfg(test)]
#[allow(
    clippy::disallowed_methods,
    reason = "the tests check the real files and processes"
)]
mod tests {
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
            let init = Command::new("sleep")
                .arg("60")
                .parent_death_signal(Signal::Kill);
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
}
