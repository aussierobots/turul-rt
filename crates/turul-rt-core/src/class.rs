//! What kind of work a task is, and the builder that says so.

use std::future::{Future, poll_fn};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::pin::pin;
use std::task::Poll;

use crate::cancel::CancellationToken;

use crate::handle::RuntimeHandle;
use crate::marker::MaybeSend;
use crate::task::{JoinError, JoinHandle};

/// What kind of work a task is. It is the whole priority vocabulary: there are no numeric levels.
///
/// A backend says with [`RuntimeHandle::schedules`] which classes it treats apart. A class it does not treat apart
/// runs as [`TaskClass::User`] does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum TaskClass {
    /// What keeps a server responsive: cancellation, status and the protocol's own traffic. The native backend runs
    /// it on workers of its own when it has `Control` workers.
    Control,
    /// Ordinary asynchronous work: a task whose class is not said.
    #[default]
    User,
    /// Work that computes for long between awaits. The native backend keeps it off the workers that serve I/O when
    /// it has compute workers.
    Cpu,
    /// Work that blocks its thread. No backend treats a future of this class apart, so it isolates nothing:
    /// synchronous work goes through [`RuntimeHandle::spawn_blocking`](crate::RuntimeHandle::spawn_blocking).
    Blocking,
}

/// Spawns a task with what is said about it: [`RuntimeHandle::task`], or a scope's `task`.
#[must_use = "nothing is spawned until `spawn`"]
pub struct TaskBuilder<'a> {
    handle: &'a RuntimeHandle,
    class: TaskClass,
    /// The cancellation of the scope that owns the task, if one does.
    scope: Option<CancellationToken>,
}

impl std::fmt::Debug for TaskBuilder<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TaskBuilder")
            .field("class", &self.class)
            .field("scoped", &self.scope.is_some())
            .finish_non_exhaustive()
    }
}

impl<'a> TaskBuilder<'a> {
    pub(crate) fn new(handle: &'a RuntimeHandle) -> Self {
        Self {
            handle,
            class: TaskClass::User,
            scope: None,
        }
    }

    pub(crate) fn scoped(handle: &'a RuntimeHandle, scope: CancellationToken) -> Self {
        Self {
            scope: Some(scope),
            ..Self::new(handle)
        }
    }

    /// The task's class. It is the task's own: what the task spawns is [`TaskClass::User`] unless it says otherwise.
    pub fn class(mut self, class: TaskClass) -> Self {
        self.class = class;
        self
    }

    /// Spawns the task, as [`RuntimeHandle::spawn`] does, or on the scope this builder came from. A scope that cancels
    /// stops its task at the task's next poll, so a task that computes is stopped only between awaits, and one waiting
    /// for a compute worker is dropped when a worker reaches it.
    pub fn spawn<F>(self, future: F) -> JoinHandle<F::Output>
    where
        F: Future + MaybeSend + 'static,
        F::Output: MaybeSend + 'static,
    {
        let Some(scope) = self.scope else {
            return self
                .handle
                .spawn_fallible(self.class, async move { Ok(future.await) });
        };
        self.handle.spawn_fallible(self.class, async move {
            let mut work = pin!(Some(future));
            let mut stop = pin!(scope.cancelled());
            poll_fn(|cx| {
                // The cancellation check runs first, so a cancelled task is dropped without being polled again.
                if stop.as_mut().poll(cx).is_ready() {
                    // Dropped here so that a destructor that panics is discarded, as when the task is aborted.
                    let _ = catch_unwind(AssertUnwindSafe(|| work.set(None)));
                    return Poll::Ready(Err(JoinError::Cancelled));
                }
                let work = work.as_mut().as_pin_mut();
                work.expect("dropped only as the task ends")
                    .poll(cx)
                    .map(Ok)
            })
            .await
        })
    }
}
