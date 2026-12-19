//! Task scopes. A scope owns the tasks spawned through it and cancels them when it closes.

use std::future::{Future, poll_fn};
use std::pin::pin;
use std::task::Poll;

use crate::cancel::CancellationToken;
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
        let token = self.token.clone();
        self.handle.spawn_fallible(async move {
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

    /// Opens a child scope. Cancelling this scope cancels the child; cancelling the child does not reach this scope.
    pub fn child(&self) -> TaskScope {
        TaskScope {
            handle: self.handle.clone(),
            token: self.token.child_token(),
        }
    }

    /// Cancels every task this scope owns, now.
    pub fn cancel(&self) {
        self.token.cancel();
    }
}

impl Drop for TaskScope {
    fn drop(&mut self) {
        self.token.cancel();
    }
}
