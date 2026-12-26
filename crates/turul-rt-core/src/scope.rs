//! Task scopes. A scope owns the tasks spawned through it and cancels them when it closes.

use std::future::{Future, poll_fn};
use std::pin::pin;
use std::task::Poll;

use crate::cancel::{CancellationToken, CancelledFuture};
use crate::class::TaskClass;
use crate::handle::RuntimeHandle;
use crate::marker::MaybeSend;
use crate::task::{JoinError, JoinHandle};

/// Owns the tasks spawned through it. Dropping the scope, or calling [`TaskScope::cancel`], cancels them at their next
/// poll boundary. A child scope is cancelled with its parent; cancelling a child leaves the parent running.
pub struct TaskScope {
    handle: RuntimeHandle,
    token: CancellationToken,
}

impl TaskScope {
    pub(crate) fn new(handle: RuntimeHandle) -> Self {
        Self {
            handle,
            token: CancellationToken::new(),
        }
    }

    /// Spawns a task owned by this scope. Its handle reports `Err(JoinError::Cancelled)` if the scope cancels first.
    pub fn spawn<F>(&self, future: F) -> JoinHandle<F::Output>
    where
        F: Future + MaybeSend + 'static,
        F::Output: MaybeSend + 'static,
    {
        self.handle().spawn(future)
    }

    /// A handle that spawns on this scope and sees its cancellation without owning it: dropping the handle does not
    /// cancel the scope, and a task that holds one is still cancelled with the scope.
    pub fn handle(&self) -> ScopeHandle {
        ScopeHandle {
            runtime: self.handle.clone(),
            token: self.token.clone(),
        }
    }

    /// Opens a child scope. Cancelling this scope cancels the child; cancelling the child does not reach this scope.
    pub fn child(&self) -> TaskScope {
        self.handle().child()
    }

    /// Cancels every task this scope owns, now.
    pub fn cancel(&self) {
        self.token.cancel();
    }
}

/// A non-owning reference to a [`TaskScope`]. Clones share the scope.
#[derive(Clone)]
pub struct ScopeHandle {
    runtime: RuntimeHandle,
    token: CancellationToken,
}

impl ScopeHandle {
    /// Spawns a task on the scope. Its handle reports `Err(JoinError::Cancelled)` if the scope cancels first, and a
    /// task spawned after the scope was cancelled is dropped without being polled.
    pub fn spawn<F>(&self, future: F) -> JoinHandle<F::Output>
    where
        F: Future + MaybeSend + 'static,
        F::Output: MaybeSend + 'static,
    {
        let token = self.token.clone();
        self.runtime.spawn_fallible(TaskClass::User, async move {
            let mut work = pin!(future);
            let mut stop = pin!(token.cancelled());
            poll_fn(|cx| {
                // The cancellation check runs first, so a cancelled task is dropped without being polled again.
                if stop.as_mut().poll(cx).is_ready() {
                    return Poll::Ready(Err(JoinError::Cancelled));
                }
                work.as_mut().poll(cx).map(Ok)
            })
            .await
        })
    }

    /// Opens a child scope that this scope's cancellation reaches.
    pub fn child(&self) -> TaskScope {
        TaskScope {
            handle: self.runtime.clone(),
            token: self.token.child_token(),
        }
    }

    /// Completes once the scope is cancelled.
    pub fn cancelled(&self) -> CancelledFuture {
        self.token.cancelled()
    }

    /// Whether the scope has been cancelled.
    pub fn is_cancelled(&self) -> bool {
        self.token.is_cancelled()
    }
}

impl Drop for TaskScope {
    fn drop(&mut self) {
        self.token.cancel();
    }
}
