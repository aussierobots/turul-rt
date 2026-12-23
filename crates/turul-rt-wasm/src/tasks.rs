//! Neither host's event loop can be told to drop a task, so each task watches its runtime's token and ends itself.

use std::cell::RefCell;
use std::future::Future;
use std::pin::Pin;
use std::task::Poll;

use turul_rt_core::{CancellationToken, ErasedTask};

/// The token of the tasks that are running or yet to run.
#[derive(Default)]
pub(crate) struct Tasks(RefCell<CancellationToken>);

impl Tasks {
    /// `task`, ending as soon as the tasks are cancelled, which drops it.
    pub(crate) fn bound(&self, task: ErasedTask) -> impl Future<Output = ()> + 'static {
        until_cancelled(self.0.borrow().clone(), task)
    }

    /// Cancels every task spawned so far. Tasks spawned afterwards are not affected.
    #[cfg(target_env = "p2")]
    pub(crate) fn cancel(&self) {
        let cancelled = self.0.replace(CancellationToken::new());
        cancelled.cancel();
    }

    /// Cancels every task, those spawned afterwards included, for a runtime that has gone.
    pub(crate) fn close(&self) {
        self.0.borrow().cancel();
    }

    /// Whether [`Tasks::close`] has been called.
    pub(crate) fn is_closed(&self) -> bool {
        self.0.borrow().is_cancelled()
    }
}

async fn until_cancelled(token: CancellationToken, task: impl Future<Output = ()>) {
    let mut cancelled = std::pin::pin!(token.cancelled());
    let mut task = std::pin::pin!(task);
    std::future::poll_fn(|cx| {
        if Pin::new(&mut cancelled).poll(cx).is_ready() {
            return Poll::Ready(());
        }
        task.as_mut().poll(cx)
    })
    .await;
}
