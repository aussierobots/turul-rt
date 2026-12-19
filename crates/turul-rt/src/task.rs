//! Join handles, join errors, and the future that runs one spawned task.
//!
//! A spawned task and its [`JoinHandle`] share one allocation, [`Shared`], that holds the output, the two wakers and
//! the abort flag. The runtime sees only a boxed [`Run`] future, so every backend gets abort, panic capture and
//! cancellation on shutdown from this module, and a backend needs nothing beyond running a future.

use std::any::Any;
use std::future::Future;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::pin::Pin;
use std::sync::{Mutex, PoisonError};
use std::task::{Context, Poll};

use pin_project_lite::pin_project;
use thiserror::Error;

use crate::context;
use crate::handle::{ErasedTask, RuntimeHandle};
use crate::marker::MaybeSend;
use primitives::{Arc, AtomicBool, AtomicWaker, Ordering, Slot};

/// The synchronisation primitives the shared state is built from. Loom replaces them with its own models, so the
/// completion, abort and join protocol can be checked under every interleaving.
#[cfg(not(loom))]
mod primitives {
    pub(super) use atomic_waker::AtomicWaker;
    pub(super) use std::sync::Arc;
    pub(super) use std::sync::atomic::{AtomicBool, Ordering};

    use crossbeam_utils::atomic::AtomicCell;

    /// Holds a value until it is taken. For a payload this size `AtomicCell` guards the value with a lock taken from a
    /// fixed global table, and it allocates nothing (a `Mutex` allocates on its first lock on some platforms).
    pub(super) struct Slot<T>(AtomicCell<Option<T>>);

    impl<T> Slot<T> {
        pub(super) fn new() -> Self {
            Self(AtomicCell::new(None))
        }

        pub(super) fn store(&self, value: T) {
            self.0.store(Some(value));
        }

        pub(super) fn take(&self) -> Option<T> {
            self.0.take()
        }
    }
}

#[cfg(loom)]
mod primitives {
    pub(super) use loom::future::AtomicWaker;
    pub(super) use loom::sync::Arc;
    pub(super) use loom::sync::atomic::{AtomicBool, Ordering};

    pub(super) struct Slot<T>(loom::sync::Mutex<Option<T>>);

    impl<T> Slot<T> {
        pub(super) fn new() -> Self {
            Self(loom::sync::Mutex::new(None))
        }

        pub(super) fn store(&self, value: T) {
            *self.0.lock().unwrap() = Some(value);
        }

        pub(super) fn take(&self) -> Option<T> {
            self.0.lock().unwrap().take()
        }
    }
}

/// The two `AtomicWaker` types name their operations differently. Registering a waker is `register` on one and
/// `register_by_ref` on the other; taking it without waking is `take` on one and `take_waker` on the other, so the
/// trait adds `take_waker` only where it is missing.
trait Register {
    fn register_waker(&self, waker: &std::task::Waker);
    #[cfg(not(loom))]
    fn take_waker(&self) -> Option<std::task::Waker>;
}

#[cfg(not(loom))]
impl Register for AtomicWaker {
    fn register_waker(&self, waker: &std::task::Waker) {
        self.register(waker);
    }

    fn take_waker(&self) -> Option<std::task::Waker> {
        self.take()
    }
}

#[cfg(loom)]
impl Register for AtomicWaker {
    fn register_waker(&self, waker: &std::task::Waker) {
        self.register_by_ref(waker);
    }
}

/// Why a task produced no output.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum JoinError {
    /// Cancelled by [`JoinHandle::abort`], by its scope, or by runtime shutdown.
    #[error("task cancelled")]
    Cancelled,
    /// The task panicked while being polled. Carries the panic payload and, when the panic was raised with a `&str` or
    /// a `String`, its message.
    #[error("{}", panic_text(.0))]
    Panicked(PanicPayload),
}

/// The payload of a task's panic, and its message when there is one. The payload sits behind a lock so that
/// [`JoinError`] is `Sync`, which a bare `Box<dyn Any + Send>` is not, and so converts into
/// `Box<dyn Error + Send + Sync>`. Both are made only on the panic path. Nothing locks the payload:
/// [`JoinError::into_panic`] consumes it.
pub struct PanicPayload {
    message: Option<String>,
    payload: Mutex<Option<Box<dyn Any + Send>>>,
}

impl std::fmt::Debug for PanicPayload {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PanicPayload")
            .field("message", &self.message)
            .finish_non_exhaustive()
    }
}

impl PanicPayload {
    fn new(payload: Box<dyn Any + Send>) -> Self {
        let message = payload
            .downcast_ref::<&str>()
            .map(|message| (*message).to_owned())
            .or_else(|| payload.downcast_ref::<String>().cloned());
        Self {
            message,
            payload: Mutex::new(Some(payload)),
        }
    }

    /// The panic message, when the panic was raised with a `&str` or a `String`, which is what `panic!` produces. A
    /// panic raised with another payload, such as `std::panic::panic_any`, has none.
    pub fn message(&self) -> Option<&str> {
        self.message.as_deref()
    }
}

/// The text of a panicked task's error: the message follows when there is one.
fn panic_text(payload: &PanicPayload) -> String {
    match payload.message() {
        Some(message) => format!("task panicked: {message}"),
        None => "task panicked".to_owned(),
    }
}

impl JoinError {
    /// Whether the task was cancelled.
    pub fn is_cancelled(&self) -> bool {
        matches!(self, JoinError::Cancelled)
    }

    /// Whether the task panicked.
    pub fn is_panic(&self) -> bool {
        matches!(self, JoinError::Panicked(_))
    }

    /// The panic payload, to inspect or to re-raise with [`std::panic::resume_unwind`].
    ///
    /// # Panics
    ///
    /// Panics if the task did not panic.
    pub fn into_panic(self) -> Box<dyn Any + Send> {
        match self {
            JoinError::Panicked(payload) => payload
                .payload
                .into_inner()
                .unwrap_or_else(PoisonError::into_inner)
                .expect("the payload is taken only here, which consumes the error"),
            JoinError::Cancelled => panic!("`into_panic` called on a cancelled task"),
        }
    }
}

/// What a task and its handle share.
struct Shared<T> {
    /// Holds the result until the handle takes it.
    output: Slot<Result<T, JoinError>>,
    /// Set by whoever ends the task first, before the result is stored. Decides who delivers the result.
    ended: AtomicBool,
    /// Set after the result is stored, so a handle that sees it can take the result.
    delivered: AtomicBool,
    aborted: AtomicBool,
    /// The task's waker as of its latest poll, so that `abort` can schedule the task.
    runner: AtomicWaker,
    /// The waker of whoever awaits the handle.
    joiner: AtomicWaker,
}

impl<T> Shared<T> {
    fn new() -> Self {
        Self {
            output: Slot::new(),
            ended: AtomicBool::new(false),
            delivered: AtomicBool::new(false),
            aborted: AtomicBool::new(false),
            runner: AtomicWaker::new(),
            joiner: AtomicWaker::new(),
        }
    }

    /// Records how the task ended and wakes the handle. Only the first call has an effect.
    fn finish(&self, result: Result<T, JoinError>) {
        if self.ended.swap(true, Ordering::SeqCst) {
            return;
        }
        self.output.store(result);
        self.delivered.store(true, Ordering::SeqCst);
        self.runner.take_waker();
        self.joiner.wake();
    }
}

/// Handle to a spawned task. Await it for the output. Dropping it detaches the task.
pub struct JoinHandle<T> {
    shared: Arc<Shared<T>>,
    /// Set once the handle has returned its result.
    returned: bool,
}

impl<T> Drop for JoinHandle<T> {
    fn drop(&mut self) {
        // Nobody awaits the task any more, so its waker (and what the waker keeps alive) is released now.
        self.shared.joiner.take_waker();
    }
}

impl<T> JoinHandle<T> {
    /// Requests cancellation at the task's next poll boundary, where the worker polling it drops its future. Awaiting
    /// afterwards reports `Cancelled`. A task that has already finished is not affected: aborting it does nothing, and
    /// awaiting it returns its output.
    pub fn abort(&self) {
        self.shared.aborted.store(true, Ordering::SeqCst);
        self.shared.runner.wake();
    }

    /// Whether the task has ended, by returning, panicking or being cancelled. Polling the handle then returns the
    /// result at once.
    pub fn is_finished(&self) -> bool {
        self.shared.delivered.load(Ordering::SeqCst)
    }
}

impl<T> Future for JoinHandle<T> {
    type Output = Result<T, JoinError>;

    /// # Panics
    ///
    /// Panics if polled again after it returned `Ready`.
    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        assert!(
            !self.returned,
            "`JoinHandle` polled after it returned its result"
        );
        // Register before looking, so that a task that finishes in between wakes this poll.
        self.shared.joiner.register_waker(cx.waker());
        match self.shared.output.take() {
            Some(result) => {
                self.returned = true;
                Poll::Ready(result)
            }
            None => Poll::Pending,
        }
    }
}

/// Reports a task that is dropped before it finishes as cancelled, which is how a runtime shutting down ends it.
struct DropGuard<T>(Arc<Shared<T>>);

impl<T> Drop for DropGuard<T> {
    fn drop(&mut self) {
        self.0.finish(Err(JoinError::Cancelled));
    }
}

/// Drops the future with the task's handle current, as it is during a poll, and without letting a panic in a
/// destructor reach the backend: the task has already ended.
fn drop_future<Fut>(mut future: Pin<&mut Option<Fut>>, handle: &mut Option<RuntimeHandle>) {
    let previous = context::install(handle.take());
    let _ = catch_unwind(AssertUnwindSafe(|| future.set(None)));
    *handle = context::install(previous);
}

pin_project! {
    /// The future a backend runs for one spawned task. It installs the task's runtime handle around each poll,
    /// drops the future when the task is aborted, catches a panic, and delivers the result to the handle.
    struct Run<Fut, T> {
        #[pin]
        future: Option<Fut>,
        // Declared after `future`, so the future is dropped first.
        ended: DropGuard<T>,
        // The handle is moved into the thread's slot for a poll and moved back after, so polling touches no
        // reference count.
        handle: Option<RuntimeHandle>,
    }

    impl<Fut, T> PinnedDrop for Run<Fut, T> {
        fn drop(this: Pin<&mut Self>) {
            // A task dropped by its backend drops its future here, with its handle current.
            let this = this.project();
            drop_future(this.future, this.handle);
        }
    }
}

impl<Fut, T> Future for Run<Fut, T>
where
    Fut: Future<Output = Result<T, JoinError>>,
{
    type Output = ();

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        let mut this = self.project();
        let shared = &this.ended.0;
        // Register before checking the flag: an abort between the two then wakes this poll.
        shared.runner.register_waker(cx.waker());
        if shared.aborted.load(Ordering::SeqCst) {
            drop_future(this.future.as_mut(), this.handle);
            shared.finish(Err(JoinError::Cancelled));
            return Poll::Ready(());
        }
        let Some(future) = this.future.as_mut().as_pin_mut() else {
            return Poll::Ready(());
        };
        let previous = context::install(this.handle.take());
        let polled = catch_unwind(AssertUnwindSafe(|| future.poll(cx)));
        *this.handle = context::install(previous);
        match polled {
            Ok(Poll::Pending) => Poll::Pending,
            Ok(Poll::Ready(result)) => {
                drop_future(this.future.as_mut(), this.handle);
                shared.finish(result);
                Poll::Ready(())
            }
            Err(payload) => {
                drop_future(this.future.as_mut(), this.handle);
                shared.finish(Err(JoinError::Panicked(PanicPayload::new(payload))));
                Poll::Ready(())
            }
        }
    }
}

/// Wraps `future` as a task for `handle`'s backend, with the handle that awaits its result. The future's own `Err`
/// becomes the handle's result, which is how a scope reports a task it cancelled.
pub(crate) fn new<T, Fut>(handle: &RuntimeHandle, future: Fut) -> (ErasedTask, JoinHandle<T>)
where
    T: MaybeSend + 'static,
    Fut: Future<Output = Result<T, JoinError>> + MaybeSend + 'static,
{
    let shared = Arc::new(Shared::new());
    let task = Box::pin(Run {
        future: Some(future),
        ended: DropGuard(Arc::clone(&shared)),
        handle: Some(handle.clone()),
    });
    (
        task,
        JoinHandle {
            shared,
            returned: false,
        },
    )
}
