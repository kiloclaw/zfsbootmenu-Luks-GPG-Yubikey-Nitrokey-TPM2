//! Starting threads: the only place a thread is started, so that every one
//! logs where the thread that started it does, and is stranded in a
//! chroot's mount namespace when that thread is.

#![allow(
    clippy::disallowed_methods,
    reason = "where threads start, carrying the tracing of the thread that starts them"
)]

use std::io;
use std::thread::{Builder, JoinHandle, Scope, ScopedJoinHandle};

use tracing::{Dispatch, Span};
use zbm_sys::namespace::MountNamespace;

/// What a worker takes from the thread that starts it: where its messages
/// go (the kernel log and the journal installed for that thread), the span
/// they belong to, and whether that thread is
/// [stranded](MountNamespace::is_stranded). A thread starts in the mount
/// namespace of the thread that starts it, so a worker of a stranded
/// thread is in the namespace that thread could not leave.
struct Tracing {
    dispatch: Dispatch,
    span: Span,
    stranded: bool,
}

impl Tracing {
    /// The tracing of the current thread.
    fn current() -> Tracing {
        Tracing {
            dispatch: tracing::dispatcher::get_default(Dispatch::clone),
            span: Span::current(),
            stranded: MountNamespace::is_stranded(),
        }
    }

    /// Runs `work` with this tracing, stranded as the thread that started
    /// it was.
    fn run<T>(self, work: impl FnOnce() -> T) -> T {
        if self.stranded {
            MountNamespace::mark_stranded();
        }
        tracing::dispatcher::with_default(&self.dispatch, || self.span.in_scope(work))
    }
}

/// Starts `work` on a thread named `name`, which logs to where this thread
/// logs, inside this thread's current span.
///
/// # Errors
///
/// When the thread cannot be created.
pub fn spawn_traced<T: Send + 'static>(
    name: &str,
    work: impl FnOnce() -> T + Send + 'static,
) -> io::Result<JoinHandle<T>> {
    let tracing = Tracing::current();
    Builder::new()
        .name(name.to_owned())
        .spawn(move || tracing.run(work))
}

/// Starts `work` in `scope`, as [`spawn_traced`] starts a thread: it may
/// borrow from outside the scope, which waits for it.
pub fn spawn_scoped_traced<'scope, T: Send + 'scope>(
    scope: &'scope Scope<'scope, '_>,
    work: impl FnOnce() -> T + Send + 'scope,
) -> ScopedJoinHandle<'scope, T> {
    let tracing = Tracing::current();
    scope.spawn(move || tracing.run(work))
}

#[cfg(test)]
mod tests;
