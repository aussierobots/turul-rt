//! Join handles and join errors.

use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll};

use futures_channel::oneshot;

use crate::handle::RawTask;

/// Why a task produced no output.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum JoinError {
    /// Cancelled by [`JoinHandle::abort`], by its scope, or by runtime shutdown.
    Cancelled,
    /// The task panicked while being polled.
    Panicked,
}

impl std::fmt::Display for JoinError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            JoinError::Cancelled => f.write_str("task cancelled"),
            JoinError::Panicked => f.write_str("task panicked"),
        }
    }
}

impl std::error::Error for JoinError {}

/// Handle to a spawned task. Await it for the output. Dropping it detaches the task.
pub struct JoinHandle<T> {
    // Dropped once the output channel reports that the sender is gone; the task's end is then read from `raw`.
    rx: Option<oneshot::Receiver<Result<T, JoinError>>>,
    raw: Box<dyn RawTask>,
}

impl<T> JoinHandle<T> {
    pub(crate) fn new(rx: oneshot::Receiver<Result<T, JoinError>>, raw: Box<dyn RawTask>) -> Self {
        Self { rx: Some(rx), raw }
    }

    /// Requests cancellation at the task's next poll boundary. Awaiting afterwards reports `Cancelled`, unless the
    /// task had already completed normally.
    pub fn abort(&self) {
        self.raw.abort();
    }
}

impl<T> Future for JoinHandle<T> {
    type Output = Result<T, JoinError>;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let this = &mut *self;
        if let Some(rx) = this.rx.as_mut() {
            match Pin::new(rx).poll(cx) {
                Poll::Ready(Ok(output)) => return Poll::Ready(output),
                Poll::Ready(Err(oneshot::Canceled)) => this.rx = None,
                Poll::Pending => return Poll::Pending,
            }
        }
        // No output was sent: the task panicked, was cancelled, or was dropped by its backend.
        match this.raw.poll_end(cx) {
            Poll::Ready(Ok(())) => Poll::Ready(Err(JoinError::Cancelled)),
            Poll::Ready(Err(error)) => Poll::Ready(Err(error)),
            Poll::Pending => Poll::Pending,
        }
    }
}
