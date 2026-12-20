//! Namespaces of the calling thread: a mount namespace of its own, which
//! the thread leaves again ([`MountNamespace`]), and a process ID
//! namespace that only chosen children enter ([`PidNamespace`]); and the
//! empty root of that namespace's process 1
//! ([`enter_detached_empty_root`]).
//!
//! Each call changes the calling thread alone, and each reads its
//! namespaces through `/proc/thread-self`: `/proc/self` names the thread
//! group's leader, whose namespaces can differ. A thread that has made a
//! mount namespace keeps its root and working directory apart from the
//! other threads' (`CLONE_FS`) once it is back, so that a `chdir` of
//! another thread no longer moves it.

use std::cell::Cell;
use std::io;
use std::marker::PhantomData;
use std::os::fd::{AsFd, OwnedFd};
use std::time::Duration;

use rustix::fs::{Mode, OFlags};
use rustix::io::Errno;
use rustix::mount::MountPropagationFlags;
use rustix::process::Pid;
use rustix::thread::{LinkNameSpaceType, UnshareFlags};

/// The calling thread's mount namespace.
const MOUNT: &str = "/proc/thread-self/ns/mnt";

/// The calling thread's process ID namespace, the one it is a member of.
const PIDS: &str = "/proc/thread-self/ns/pid";

/// The process ID namespace of the calling thread's next children.
const PIDS_FOR_CHILDREN: &str = "/proc/thread-self/ns/pid_for_children";

/// How many times a return to a mount namespace is tried again, and how
/// long apart ([`enter`]).
const ATTEMPTS: u32 = 50;
const PAUSE: Duration = Duration::from_millis(10);

thread_local! {
    /// Whether the calling thread could not go back from a mount namespace
    /// it made ([`MountNamespace::is_stranded`]).
    static STRANDED: Cell<bool> = const { Cell::new(false) };
}

/// The namespace that `path` names, open.
fn open_namespace(path: &str) -> io::Result<OwnedFd> {
    let flags = OFlags::RDONLY | OFlags::CLOEXEC;
    rustix::fs::open(path, flags, Mode::empty()).map_err(io::Error::from)
}

/// Gives the calling thread the new namespaces of `flags`, which name
/// namespaces alone (`NEWNS`, `NEWPID`).
fn unshare(flags: UnshareFlags) -> io::Result<()> {
    let flags = flags & (UnshareFlags::NEWNS | UnshareFlags::NEWPID);
    // SAFETY: `unshare` is unsafe for `CLONE_FILES` alone, which gives the
    // thread a table of descriptors of its own; `flags` holds no other
    // flag than the two namespaces.
    Ok(unsafe { rustix::thread::unshare_unsafe(flags) }?)
}

/// Moves the calling thread into the namespace `fd`, of `kind`. A thread
/// that this one started inside a mount namespace can still share its
/// root and working directory for a moment after it ended, and the return
/// fails with `EINVAL` until it does not: that is tried again, up to
/// [`ATTEMPTS`] times [`PAUSE`] apart.
#[allow(
    clippy::disallowed_methods,
    reason = "the kernel lets go of an ended thread's directories in its own time"
)]
fn enter(fd: &OwnedFd, kind: LinkNameSpaceType) -> io::Result<()> {
    let mut attempts = 0;
    loop {
        match rustix::thread::move_into_link_name_space(fd.as_fd(), Some(kind)) {
            Err(Errno::INVAL) if kind == LinkNameSpaceType::Mount && attempts < ATTEMPTS => {
                attempts += 1;
                std::thread::sleep(PAUSE);
            }
            result => return Ok(result?),
        }
    }
}

/// Where a thread goes back to: its mount namespace, its root and its
/// working directory. A return to a mount namespace changes the root and
/// the working directory to the namespace's root, which is not the
/// thread's root when it runs in a `chroot`.
#[derive(Debug)]
struct Back {
    namespace: OwnedFd,
    root: OwnedFd,
    directory: Option<OwnedFd>,
}

impl Back {
    /// The calling thread's mount namespace, root, and working directory
    /// if that can be opened.
    fn here() -> io::Result<Back> {
        let namespace = open_namespace(MOUNT)?;
        let flags = OFlags::PATH | OFlags::DIRECTORY | OFlags::CLOEXEC;
        let root = rustix::fs::open("/", flags, Mode::empty())?;
        let directory = rustix::fs::open(".", flags, Mode::empty()).ok();
        Ok(Back {
            namespace,
            root,
            directory,
        })
    }

    /// Moves the calling thread back: into the namespace, then into its
    /// root (`chroot`, which the return needs `CAP_SYS_CHROOT` for
    /// already), then into its working directory, or the root's top.
    fn go(&self) -> io::Result<()> {
        enter(&self.namespace, LinkNameSpaceType::Mount)?;
        rustix::process::fchdir(&self.root)?;
        rustix::process::chroot(c".")?;
        if let Some(directory) = &self.directory {
            rustix::process::fchdir(directory)?;
        }
        Ok(())
    }
}

/// The calling thread in a mount namespace of its own, whose mounts reach
/// no other namespace and receive none (`unshare -m --propagation
/// private`). The thread goes back to the namespace, the root and the
/// working directory it had at [`end`](MountNamespace::end), or when this
/// is dropped. It is not `Send`: the namespace is the thread's.
#[derive(Debug)]
pub struct MountNamespace {
    back: Option<Back>,
    thread: PhantomData<*const ()>,
}

impl MountNamespace {
    /// Moves the calling thread into a new mount namespace, a copy of its
    /// own, and makes every mount in it private: from then on, a mount or
    /// unmount on either side stays there.
    ///
    /// # Errors
    ///
    /// When the namespace cannot be made (`EPERM` without
    /// `CAP_SYS_ADMIN`), or its mounts cannot be made private; the thread
    /// is then back where it was.
    pub fn private() -> io::Result<MountNamespace> {
        let back = Back::here()?;
        unshare(UnshareFlags::NEWNS)?;
        let namespace = MountNamespace {
            back: Some(back),
            thread: PhantomData,
        };
        // On a failure, dropping the namespace moves the thread back.
        let propagation = MountPropagationFlags::REC | MountPropagationFlags::PRIVATE;
        rustix::mount::mount_change(c"/", propagation)?;
        Ok(namespace)
    }

    /// Moves the calling thread back to the mount namespace, the root and
    /// the working directory it had. The namespace ends with the last
    /// process in it, and its mounts with it.
    ///
    /// # Errors
    ///
    /// When the thread cannot go back; it then stays in the namespace, or
    /// in another root, and is [stranded](MountNamespace::is_stranded).
    pub fn end(mut self) -> io::Result<()> {
        self.leave()
    }

    fn leave(&mut self) -> io::Result<()> {
        let Some(back) = self.back.take() else {
            return Ok(());
        };
        back.go().inspect_err(|_| MountNamespace::mark_stranded())
    }

    /// Whether the calling thread made a mount namespace and could not go
    /// back from it, by [`end`](MountNamespace::end) or a drop. That is
    /// kept by the thread itself, not read from `/proc`, which the
    /// namespace it stays in may have changed; it holds for the rest of the
    /// thread's life.
    pub fn is_stranded() -> bool {
        STRANDED.with(Cell::get)
    }

    /// Marks the calling thread [stranded](MountNamespace::is_stranded),
    /// as a thread started by a stranded thread is: it starts in the mount
    /// namespace that thread could not leave.
    pub fn mark_stranded() {
        STRANDED.with(|stranded| stranded.set(true));
    }
}

impl Drop for MountNamespace {
    fn drop(&mut self) {
        let _ = self.leave();
    }
}

/// A process ID namespace that the calling thread made and left at once.
/// Its first process, which the thread started in it, is its process 1;
/// the thread's other children stay in the thread's namespace, except
/// those started with [`spawn_in`](PidNamespace::spawn_in). Once its
/// process 1 has ended, nothing more can start in it.
///
/// No thread can start while the next children of the calling thread are
/// to be in another process ID namespace, so each call here starts one
/// child and moves the thread back at once.
///
/// Its programs are started by the thread that made it, or by the thread
/// that took it from a descriptor: that thread's mount namespace is the
/// one its programs are to share.
#[derive(Debug)]
pub struct PidNamespace {
    fd: OwnedFd,
    thread: Pid,
}

impl From<OwnedFd> for PidNamespace {
    /// The process ID namespace that `fd` names, a link of a `ns`
    /// directory of `/proc`, whose programs the calling thread starts.
    fn from(fd: OwnedFd) -> PidNamespace {
        PidNamespace {
            fd,
            thread: rustix::thread::gettid(),
        }
    }
}

impl PidNamespace {
    /// Makes a new process ID namespace, below the calling thread's, and
    /// has `spawn`, which must start one process, start its process 1.
    ///
    /// # Errors
    ///
    /// When the namespace cannot be made (`EPERM` without
    /// `CAP_SYS_ADMIN`), `spawn` fails, or the thread cannot go back. A
    /// process started is then dropped, so a caller that must end it on
    /// every path keeps it from inside `spawn`.
    pub fn create_with<T>(spawn: impl FnOnce() -> io::Result<T>) -> io::Result<(PidNamespace, T)> {
        let active = open_namespace(PIDS)?;
        unshare(UnshareFlags::NEWPID)?;
        let started = spawn().and_then(|child| Ok((open_namespace(PIDS_FOR_CHILDREN)?, child)));
        enter(&active, LinkNameSpaceType::ProcessID)?;
        let (fd, child) = started?;
        Ok((PidNamespace::from(fd), child))
    }

    /// Has `spawn`, which must start one process, start it in this
    /// namespace. The process is this thread's child, not a child of the
    /// namespace's process 1, so this process must collect it: until it
    /// does, the namespace's process 1 cannot finish ending.
    ///
    /// # Errors
    ///
    /// `InvalidInput` on a thread other than the one that made the
    /// namespace, whose program would not share its mount namespace; when
    /// the thread cannot enter the namespace or go back, or `spawn` fails:
    /// with `ENOMEM` once the namespace's process 1 has ended. A process
    /// started before the thread could not go back is killed and
    /// collected.
    pub fn spawn_in(
        &self,
        spawn: impl FnOnce() -> io::Result<std::process::Child>,
    ) -> io::Result<std::process::Child> {
        if rustix::thread::gettid() != self.thread {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "a process ID namespace's programs start on the thread that made it",
            ));
        }
        let active = open_namespace(PIDS)?;
        enter(&self.fd, LinkNameSpaceType::ProcessID)?;
        let started = spawn();
        if let Err(error) = enter(&active, LinkNameSpaceType::ProcessID) {
            if let Ok(mut child) = started {
                let _ = child.kill();
                let _ = child.wait();
            }
            return Err(error);
        }
        started
    }
}

/// Makes the calling thread's root an empty, read-only `tmpfs` that is
/// mounted nowhere, and its working directory that root's top: the root
/// of a process that is to keep none of the files it started among.
/// Nothing is mounted for it (`fsopen` and `fsmount`, without
/// `move_mount`), so `..` stays inside, and `/proc/PID/root` of the
/// process lists nothing. The root is the thread's alone only when it
/// shares no directories with another thread, as in a process of one
/// thread, or a thread in a [`MountNamespace`] of its own.
///
/// # Errors
///
/// When the `tmpfs` cannot be made (`EPERM` without `CAP_SYS_ADMIN`;
/// before Linux 5.2, which has no `fsopen`), or entered (`EPERM` without
/// `CAP_SYS_CHROOT`); the root is then as it was.
pub fn enter_detached_empty_root() -> io::Result<()> {
    use rustix::mount::{FsMountFlags, FsOpenFlags, MountAttrFlags};
    let tmpfs = rustix::mount::fsopen("tmpfs", FsOpenFlags::FSOPEN_CLOEXEC)?;
    rustix::mount::fsconfig_create(&tmpfs)?;
    let flags = FsMountFlags::FSMOUNT_CLOEXEC;
    let root = rustix::mount::fsmount(&tmpfs, flags, MountAttrFlags::MOUNT_ATTR_RDONLY)?;
    let here = rustix::fs::open(
        ".",
        OFlags::PATH | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    )?;
    rustix::process::fchdir(&root)?;
    if let Err(error) = rustix::process::chroot(c".") {
        let _ = rustix::process::fchdir(&here);
        return Err(error.into());
    }
    Ok(rustix::process::chdir(c"/")?)
}

/// Checks that the calling thread can make a mount namespace and, when
/// `pids` holds, a process ID namespace: each is made and left at once.
///
/// # Errors
///
/// The error of the first that cannot be made or left.
pub fn probe(pids: bool) -> io::Result<()> {
    let mount = MountNamespace::private()?;
    let made = if pids {
        open_namespace(PIDS).and_then(|active| {
            unshare(UnshareFlags::NEWPID)?;
            enter(&active, LinkNameSpaceType::ProcessID)
        })
    } else {
        Ok(())
    };
    let left = mount.end();
    made.and(left)
}

#[cfg(test)]
mod tests;
