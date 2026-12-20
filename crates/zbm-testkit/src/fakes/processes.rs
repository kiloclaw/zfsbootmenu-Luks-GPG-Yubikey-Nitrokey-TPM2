//! Recorded signals and namespaces.

use std::sync::{Arc, Mutex};

use crate::sync::lock;
use std::collections::BTreeSet;
use std::io;
use std::os::fd::OwnedFd;

use zbm_platform::Command;
use zbm_platform::process::{ChrootNamespace, PidSpace, Processes, Signal};

/// What a chroot's namespaces did, in order.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum NamespaceEvent {
    /// The namespaces were probed; a process ID namespace too when this
    /// holds.
    Probed(bool),
    /// The calling thread entered a mount namespace of its own.
    Entered,
    /// A process ID namespace was made, with this command as its process 1.
    PidSpace(Box<Command>),
    /// The namespaces ended, by [`ChrootNamespace::end`] or a drop.
    Ended,
}

/// A [`Processes`] that records the signals sent instead of sending them,
/// and the namespaces made instead of making them. Its clones share what
/// they record, so that a responder of a fake runner can tell whether a
/// namespace is entered ([`in_namespace`](FakeProcesses::in_namespace)).
#[derive(Clone)]
pub struct FakeProcesses {
    id: u32,
    signals: Arc<Mutex<Vec<(u32, Signal)>>>,
    gone: Arc<Mutex<BTreeSet<u32>>>,
    namespaces: Arc<Mutex<Namespaces>>,
}

/// Which namespaces fail.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum Refused {
    /// None.
    #[default]
    Nothing,
    /// Process ID namespaces alone
    /// ([`FakeProcesses::fail_pid_namespaces`]).
    Pids,
    /// Every one, and the probes ([`FakeProcesses::fail_namespaces`]).
    All,
}

/// The namespaces' record.
#[derive(Default)]
struct Namespaces {
    events: Vec<NamespaceEvent>,
    entered: usize,
    refused: Refused,
    /// Whether the next end fails ([`FakeProcesses::fail_namespace_end`]).
    stuck: bool,
    /// Whether an end failed.
    stranded: bool,
}

impl Default for FakeProcesses {
    fn default() -> FakeProcesses {
        FakeProcesses::new(4242)
    }
}

impl FakeProcesses {
    /// Processes in which this one has the ID `id`.
    pub fn new(id: u32) -> FakeProcesses {
        FakeProcesses {
            id,
            signals: Arc::new(Mutex::new(Vec::new())),
            gone: Arc::new(Mutex::new(BTreeSet::new())),
            namespaces: Arc::new(Mutex::new(Namespaces::default())),
        }
    }

    /// Makes signals to `pid` fail as for a process that has ended.
    pub fn end(&self, pid: u32) {
        lock(&self.gone).insert(pid);
    }

    /// The signals sent so far, with their targets.
    pub fn signals(&self) -> Vec<(u32, Signal)> {
        lock(&self.signals).clone()
    }

    /// Makes every namespace, and every probe, fail with
    /// `PermissionDenied`, as without `CAP_SYS_ADMIN`.
    pub fn fail_namespaces(&self) -> &FakeProcesses {
        lock(&self.namespaces).refused = Refused::All;
        self
    }

    /// Makes every process ID namespace fail with `PermissionDenied`,
    /// after the mount namespace was made, as when its process 1 cannot
    /// start; probes still pass.
    pub fn fail_pid_namespaces(&self) -> &FakeProcesses {
        lock(&self.namespaces).refused = Refused::Pids;
        self
    }

    /// Makes the next end of a mount namespace fail, by
    /// [`ChrootNamespace::end`] or a drop, as when the thread cannot go
    /// back: the namespace stays entered, nothing is recorded, and
    /// [`Processes::in_initial_mount_namespace`] is false from then on.
    pub fn fail_namespace_end(&self) -> &FakeProcesses {
        lock(&self.namespaces).stuck = true;
        self
    }

    /// What the namespaces did so far.
    pub fn namespace_events(&self) -> Vec<NamespaceEvent> {
        lock(&self.namespaces).events.clone()
    }

    /// Whether a mount namespace is entered and has not ended.
    pub fn in_namespace(&self) -> bool {
        lock(&self.namespaces).entered > 0
    }

    /// Records `event`, or refuses it when namespaces fail.
    fn record(&self, event: NamespaceEvent) -> io::Result<()> {
        let mut namespaces = lock(&self.namespaces);
        if namespaces.refused == Refused::All && event != NamespaceEvent::Ended {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        match event {
            NamespaceEvent::Entered => namespaces.entered += 1,
            NamespaceEvent::Ended => namespaces.entered -= 1,
            NamespaceEvent::Probed(_) | NamespaceEvent::PidSpace(_) => {}
        }
        namespaces.events.push(event);
        Ok(())
    }
}

impl Processes for FakeProcesses {
    fn id(&self) -> u32 {
        self.id
    }

    fn signal(&self, pid: u32, signal: Signal) -> io::Result<()> {
        if lock(&self.gone).contains(&pid) {
            // ESRCH, as kill(2) reports it.
            return Err(io::Error::from_raw_os_error(3));
        }
        lock(&self.signals).push((pid, signal));
        Ok(())
    }

    fn mount_namespace(&self) -> io::Result<Box<dyn ChrootNamespace + '_>> {
        self.record(NamespaceEvent::Entered)?;
        Ok(Box::new(FakeNamespace {
            processes: self,
            ended: false,
            init: false,
        }))
    }

    fn probe_namespaces(&self, pids: bool) -> io::Result<()> {
        self.record(NamespaceEvent::Probed(pids))
    }

    fn in_initial_mount_namespace(&self) -> bool {
        !lock(&self.namespaces).stranded
    }
}

/// A recorded namespace, which records its end when it is dropped if it
/// was not ended before.
struct FakeNamespace<'a> {
    processes: &'a FakeProcesses,
    ended: bool,
    /// Whether it has a process ID namespace.
    init: bool,
}

impl FakeNamespace<'_> {
    /// Records the end, once; fails, recording nothing, when the end is
    /// to fail ([`FakeProcesses::fail_namespace_end`]).
    fn finish(&mut self) -> io::Result<()> {
        if std::mem::replace(&mut self.ended, true) {
            return Ok(());
        }
        {
            let mut namespaces = lock(&self.processes.namespaces);
            if std::mem::take(&mut namespaces.stuck) {
                namespaces.stranded = true;
                return Err(io::Error::other("cannot go back to the mount namespace"));
            }
        }
        self.processes.record(NamespaceEvent::Ended)
    }
}

impl ChrootNamespace for FakeNamespace<'_> {
    /// Refuses, as the real one does, a second process 1 and one that is
    /// to start in a process ID namespace already.
    fn pid_namespace(&mut self, init: &Command) -> io::Result<PidSpace> {
        if self.init || init.get_pid_namespace().is_some() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "a process ID namespace has one process 1",
            ));
        }
        if lock(&self.processes.namespaces).refused == Refused::Pids {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        self.processes
            .record(NamespaceEvent::PidSpace(Box::new(init.clone())))?;
        self.init = true;
        // A descriptor of no namespace, which only names the token.
        let (reader, _writer) = io::pipe()?;
        Ok(PidSpace::from(OwnedFd::from(reader)))
    }

    fn end(mut self: Box<Self>) -> io::Result<()> {
        self.finish()
    }
}

impl Drop for FakeNamespace<'_> {
    fn drop(&mut self) {
        let _ = self.finish();
    }
}
