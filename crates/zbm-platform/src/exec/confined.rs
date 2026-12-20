//! What a command started in a chroot's namespaces is given: the process
//! ID namespace it starts in, the capabilities it gives up, and the signal
//! it gets when the thread that started it ends. Few commands have any,
//! so they are kept apart, and a command without them stays small.

use std::io;

use super::{Command, Signal, spawn_here};
use crate::process::PidSpace;

/// The namespace, capabilities and death signal of a command.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(super) struct Confined {
    pid_namespace: Option<PidSpace>,
    drop_capabilities: u64,
    parent_death_signal: Option<Signal>,
}

impl Command {
    /// What is set of the namespace, capabilities and death signal, made
    /// on first use.
    fn confined_mut(&mut self) -> &mut Confined {
        self.confined.get_or_insert_with(Box::default)
    }

    /// Starts the program in the process ID namespace `space`, whose
    /// process 1 runs already.
    #[must_use]
    pub fn pid_namespace(mut self, space: PidSpace) -> Command {
        self.confined_mut().pid_namespace = Some(space);
        self
    }

    /// The process ID namespace the program starts in, if not this
    /// process's.
    pub fn get_pid_namespace(&self) -> Option<&PidSpace> {
        self.confined.as_ref()?.pid_namespace.as_ref()
    }

    /// Has the program give up the capabilities whose bits `mask` holds,
    /// once it is in its root, from every set, the bounding set too, so
    /// that nothing it runs gets them back; with those of an earlier call.
    /// A mask of 0 leaves the command as it was, equal to one that never
    /// gave any up.
    #[must_use]
    pub fn drop_capabilities(mut self, mask: u64) -> Command {
        if mask != 0 {
            self.confined_mut().drop_capabilities |= mask;
        }
        self
    }

    /// The capabilities the program gives up, as a mask of their numbers'
    /// bits; 0 for none.
    pub fn get_drop_capabilities(&self) -> u64 {
        self.confined
            .as_ref()
            .map_or(0, |confined| confined.drop_capabilities)
    }

    /// Has the program get `signal` when the thread that starts it ends.
    #[must_use]
    pub fn parent_death_signal(mut self, signal: Signal) -> Command {
        self.confined_mut().parent_death_signal = Some(signal);
        self
    }

    /// The signal the program gets when the thread that started it ends,
    /// if any.
    pub fn get_parent_death_signal(&self) -> Option<Signal> {
        self.confined.as_ref()?.parent_death_signal
    }
}

/// Starts `process`, which runs `command`, in the command's process ID
/// namespace if it has one. The thread is in that namespace for the
/// `fork` alone, as no thread can start while it is.
pub(super) fn spawn(
    process: &mut std::process::Command,
    command: &Command,
) -> io::Result<std::process::Child> {
    match command.get_pid_namespace() {
        Some(space) => space.namespace().spawn_in(|| spawn_here(process)),
        None => spawn_here(process),
    }
}
