//! Join handles, join errors, and the futures that run one spawned task.
//!
//! [`Body`] is the one definition of what running a task means: it installs the task's handle around every poll,
//! catches a panic, and drops the future with the handle installed. A task reaches a backend in one of two forms.
//!
//! - Wrapped: [`Run`] adds a record, [`Shared`], that the task and its [`JoinHandle`] share, and a backend polls the
//!   boxed result. Every backend can run this form, and gets abort, panic capture and cancellation on shutdown from
//!   this module. It allocates twice beyond the backend's own task.
//! - Executor: the backend's executor allocates the task record and the [`JoinHandle`] reads it through the
//!   executor's own task handle. It allocates once.

use std::any::Any;
use std::future::Future;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::pin::Pin;
use std::sync::{Mutex, PoisonError};
use std::task::{Context, Poll, Waker};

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
    repr: Repr<T>,
    /// Set once the handle has returned its result.
    returned: bool,
}

/// Where the handle finds the task's result: in the record it shares with a wrapped task, or in the executor's task.
enum Repr<T> {
    Shared(Arc<Shared<T>>),
    #[cfg(all(
        any(feature = "executor", feature = "reference-executor"),
        not(any(loom, target_arch = "wasm32"))
    ))]
    Executor(executor::Handle<T>),
}

impl<T> Drop for JoinHandle<T> {
    fn drop(&mut self) {
        match &mut self.repr {
            // Nobody awaits the task any more, so its waker (and what the waker keeps alive) is released now.
            Repr::Shared(shared) => {
                shared.joiner.take_waker();
            }
            #[cfg(all(
                any(feature = "executor", feature = "reference-executor"),
                not(any(loom, target_arch = "wasm32"))
            ))]
            Repr::Executor(handle) => handle.detach(),
        }
    }
}

impl<T> JoinHandle<T> {
    /// Requests cancellation at the task's next poll boundary, where the worker polling it drops its future. Awaiting
    /// afterwards reports `Cancelled`, and only once the future has been dropped. A task that has already finished is
    /// not affected: aborting it does nothing, and awaiting it returns its output.
    pub fn abort(&self) {
        match &self.repr {
            Repr::Shared(shared) => {
                shared.aborted.store(true, Ordering::SeqCst);
                shared.runner.wake();
            }
            #[cfg(all(
                any(feature = "executor", feature = "reference-executor"),
                not(any(loom, target_arch = "wasm32"))
            ))]
            Repr::Executor(handle) => handle.abort(),
        }
    }

    /// Whether the task has ended, by returning, panicking or being cancelled. Polling the handle then returns the
    /// result at once.
    pub fn is_finished(&self) -> bool {
        match &self.repr {
            Repr::Shared(shared) => shared.delivered.load(Ordering::SeqCst),
            #[cfg(all(
                any(feature = "executor", feature = "reference-executor"),
                not(any(loom, target_arch = "wasm32"))
            ))]
            Repr::Executor(handle) => handle.is_finished(),
        }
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
        let polled = match &mut self.repr {
            Repr::Shared(shared) => {
                // Register before looking, so that a task that finishes in between wakes this poll.
                shared.joiner.register_waker(cx.waker());
                match shared.output.take() {
                    Some(result) => Poll::Ready(result),
                    None => Poll::Pending,
                }
            }
            #[cfg(all(
                any(feature = "executor", feature = "reference-executor"),
                not(any(loom, target_arch = "wasm32"))
            ))]
            Repr::Executor(handle) => handle.poll(cx),
        };
        if polled.is_ready() {
            self.returned = true;
        }
        polled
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
    let Some(own) = handle.take() else {
        let _ = catch_unwind(AssertUnwindSafe(|| future.set(None)));
        return;
    };
    let previous = context::install(Some(own));
    let _ = catch_unwind(AssertUnwindSafe(|| future.set(None)));
    *handle = context::install(previous);
}

pin_project! {
    /// What running one task means, whatever the backend: it installs the task's runtime handle around each poll,
    /// catches a panic, and drops the future with the handle installed when the task ends, is cancelled or is dropped.
    struct Body<Fut> {
        #[pin]
        future: Option<Fut>,
        // The handle is moved into the thread's slot for a poll and moved back after, so polling touches no
        // reference count. A task on an executor that its backend's threads have entered holds none: the thread
        // already has the runtime current.
        handle: Option<RuntimeHandle>,
    }

    impl<Fut> PinnedDrop for Body<Fut> {
        fn drop(this: Pin<&mut Self>) {
            // A task dropped by its backend or its executor drops its future here, with its handle current.
            let this = this.project();
            drop_future(this.future, this.handle);
        }
    }
}

impl<Fut> Body<Fut> {
    fn new(handle: &RuntimeHandle, future: Fut) -> Self {
        Self {
            future: Some(future),
            handle: Some(handle.clone()),
        }
    }

    /// A body for a task that runs on threads which already have its runtime current.
    #[cfg(all(feature = "executor", not(any(loom, target_arch = "wasm32"))))]
    fn scoped(future: Fut) -> Self {
        Self {
            future: Some(future),
            handle: None,
        }
    }

    /// Drops the future now, with the handle installed.
    fn cancel(self: Pin<&mut Self>) {
        let this = self.project();
        drop_future(this.future, this.handle);
    }
}

impl<Fut, T> Future for Body<Fut>
where
    Fut: Future<Output = Result<T, JoinError>>,
{
    type Output = Result<T, JoinError>;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let mut this = self.project();
        let Some(future) = this.future.as_mut().as_pin_mut() else {
            return Poll::Ready(Err(JoinError::Cancelled));
        };
        let polled = match this.handle.take() {
            Some(own) => {
                let previous = context::install(Some(own));
                let polled = catch_unwind(AssertUnwindSafe(|| future.poll(cx)));
                *this.handle = context::install(previous);
                polled
            }
            None => catch_unwind(AssertUnwindSafe(|| future.poll(cx))),
        };
        match polled {
            Ok(Poll::Pending) => Poll::Pending,
            Ok(Poll::Ready(result)) => {
                drop_future(this.future.as_mut(), this.handle);
                Poll::Ready(result)
            }
            Err(payload) => {
                drop_future(this.future.as_mut(), this.handle);
                Poll::Ready(Err(JoinError::Panicked(PanicPayload::new(payload))))
            }
        }
    }
}

pin_project! {
    /// The future a backend runs for the wrapped form: the body, then the record that the handle shares.
    struct Run<Fut, T> {
        #[pin]
        body: Body<Fut>,
        // Declared after `body`, so the future is dropped first and the handle then reports the cancellation.
        ended: DropGuard<T>,
        // The waker last registered for `abort`, so that a poll with the same one registers nothing.
        registered: Option<Waker>,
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
        // Register before checking the flag: an abort between the two then wakes this poll. Only `abort` takes the
        // registered waker while the task runs, after it has set the flag, so a waker registered before needs no
        // second registration: either the abort finds it, or this poll finds the flag.
        if !this
            .registered
            .as_ref()
            .is_some_and(|waker| waker.will_wake(cx.waker()))
        {
            shared.runner.register_waker(cx.waker());
            *this.registered = Some(cx.waker().clone());
        }
        if shared.aborted.load(Ordering::SeqCst) {
            this.body.as_mut().cancel();
            *this.registered = None;
            shared.finish(Err(JoinError::Cancelled));
            return Poll::Ready(());
        }
        match this.body.poll(cx) {
            Poll::Pending => Poll::Pending,
            Poll::Ready(result) => {
                // A backend that keeps the finished task must not keep its waker with it.
                *this.registered = None;
                shared.finish(result);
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
        body: Body::new(handle, future),
        ended: DropGuard(Arc::clone(&shared)),
        registered: None,
    });
    (
        task,
        JoinHandle {
            repr: Repr::Shared(shared),
            returned: false,
        },
    )
}

/// Spawns `future` as a task on `executor`, which allocates the task record, and returns the handle that reads it. The
/// task carries `handle` unless the threads that run the executor already have the runtime current (`scoped`).
#[cfg(all(feature = "executor", not(any(loom, target_arch = "wasm32"))))]
pub(crate) fn spawn_on<T, Fut>(
    executor: &turul_rt_executor::Executor,
    handle: &RuntimeHandle,
    scoped: bool,
    future: Fut,
) -> JoinHandle<T>
where
    T: Send + 'static,
    Fut: Future<Output = Result<T, JoinError>> + Send + 'static,
{
    let body = if scoped {
        Body::scoped(future)
    } else {
        Body::new(handle, future)
    };
    let task = executor::Task::Own(executor.spawn(executor::Contained { body }).fallible());
    JoinHandle {
        repr: Repr::Executor(executor::Handle::new(task, executor::Task::cancel)),
        returned: false,
    }
}

/// The same on an `async-executor`, which the task always carries its handle for.
#[cfg(all(feature = "reference-executor", not(any(loom, target_arch = "wasm32"))))]
pub(crate) fn spawn_on_reference<T, Fut>(
    executor: &async_executor::Executor<'static>,
    handle: &RuntimeHandle,
    future: Fut,
) -> JoinHandle<T>
where
    T: Send + 'static,
    Fut: Future<Output = Result<T, JoinError>> + Send + 'static,
{
    let body = executor::Contained {
        body: Body::new(handle, future),
    };
    let task = executor::Task::Reference(executor.spawn(body).fallible());
    JoinHandle {
        repr: Repr::Executor(executor::Handle::new(task, executor::Task::cancel)),
        returned: false,
    }
}

/// The handle's side of a task whose record the executor allocated.
#[cfg(all(
    any(feature = "executor", feature = "reference-executor"),
    not(any(loom, target_arch = "wasm32"))
))]
mod executor {
    use std::future::Future;
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use std::pin::Pin;
    use std::task::{Context, Poll, Waker};

    use parking_lot::Mutex;

    use super::JoinError;

    pub(super) type Outcome<T> = Result<T, JoinError>;

    /// The result while the executor holds it. One that nobody takes is destroyed by the executor, where a panic ends
    /// the process, so its destructor's panic is contained here.
    pub(super) struct Kept<T>(Option<Outcome<T>>);

    impl<T> Drop for Kept<T> {
        fn drop(&mut self) {
            if let Some(outcome) = self.0.take() {
                let _ = catch_unwind(AssertUnwindSafe(|| drop(outcome)));
            }
        }
    }

    impl<T> Kept<T> {
        fn take(mut self) -> Outcome<T> {
            self.0.take().expect("taken only here")
        }
    }

    pin_project_lite::pin_project! {
        /// A task's body whose result is [`Kept`].
        pub(super) struct Contained<F> {
            #[pin]
            pub(super) body: F,
        }
    }

    impl<F, T> Future for Contained<F>
    where
        F: Future<Output = Outcome<T>>,
    {
        type Output = Kept<T>;

        fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Kept<T>> {
            self.project()
                .body
                .poll(cx)
                .map(|outcome| Kept(Some(outcome)))
        }
    }
    pub(super) type Cancel<T> = Pin<Box<dyn Future<Output = Option<Outcome<T>>> + Send>>;

    /// A task as the executor that allocated it gives it, which only differs in the type.
    pub(super) enum Task<T> {
        #[cfg(feature = "executor")]
        Own(async_task::FallibleTask<Kept<T>>),
        #[cfg(feature = "reference-executor")]
        Reference(async_executor::FallibleTask<Kept<T>>),
    }

    impl<T> Task<T> {
        fn is_finished(&self) -> bool {
            match self {
                #[cfg(feature = "executor")]
                Self::Own(task) => task.is_finished(),
                #[cfg(feature = "reference-executor")]
                Self::Reference(task) => task.is_finished(),
            }
        }

        fn detach(self) {
            match self {
                #[cfg(feature = "executor")]
                Self::Own(task) => task.detach(),
                #[cfg(feature = "reference-executor")]
                Self::Reference(task) => task.detach(),
            }
        }
    }

    impl<T: Send + 'static> Task<T> {
        /// Starts the cancellation: polling the returned future is what requests it.
        pub(super) fn cancel(self) -> Cancel<T> {
            match self {
                #[cfg(feature = "executor")]
                Self::Own(task) => Box::pin(async { task.cancel().await.map(Kept::take) }),
                #[cfg(feature = "reference-executor")]
                Self::Reference(task) => Box::pin(async { task.cancel().await.map(Kept::take) }),
            }
        }
    }

    impl<T> Future for Task<T> {
        type Output = Option<Outcome<T>>;

        fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
            match self.get_mut() {
                #[cfg(feature = "executor")]
                Self::Own(task) => Pin::new(task).poll(cx).map(|kept| kept.map(Kept::take)),
                #[cfg(feature = "reference-executor")]
                Self::Reference(task) => Pin::new(task).poll(cx).map(|kept| kept.map(Kept::take)),
            }
        }
    }

    enum State<T> {
        /// The task may still be running.
        Running(Task<T>),
        /// Cancellation was requested and the future is not yet dropped. `waker` is the one the handle was last
        /// polled with since then: polling the cancellation registers its waker as the one to wake, so a poll with
        /// another waker (from `is_finished`) would unregister the awaiting task.
        Cancelling {
            cancel: Cancel<T>,
            waker: Option<Waker>,
        },
        /// Taken out of the lock while the cancellation is polled, so that a waker that runs meanwhile cannot re-enter it.
        Busy,
        /// The result, found when an abort came after the task had finished. Boxed so that the handle stays `Unpin`
        /// whatever the output is.
        Done(Box<Outcome<T>>),
        /// The handle returned its result.
        Taken,
    }

    /// A state that `abort` and `is_finished` change through `&self`, so it sits behind a lock that allocates nothing
    /// (a std `Mutex` allocates on its first lock on some platforms).
    pub(super) struct Handle<T> {
        state: Mutex<State<T>>,
        /// Starts the cancellation of a task. It is made where the output is known to be `Send`, so that the handle
        /// itself needs no bound.
        cancel: fn(Task<T>) -> Cancel<T>,
    }

    impl<T> Handle<T> {
        pub(super) fn new(task: Task<T>, cancel: fn(Task<T>) -> Cancel<T>) -> Self {
            Self {
                state: Mutex::new(State::Running(task)),
                cancel,
            }
        }

        pub(super) fn poll(&mut self, cx: &mut Context<'_>) -> Poll<Outcome<T>> {
            let state = self.state.get_mut();
            match std::mem::replace(state, State::Taken) {
                State::Running(mut task) => match Pin::new(&mut task).poll(cx) {
                    Poll::Ready(outcome) => {
                        Poll::Ready(outcome.unwrap_or(Err(JoinError::Cancelled)))
                    }
                    Poll::Pending => {
                        *state = State::Running(task);
                        Poll::Pending
                    }
                },
                State::Cancelling { mut cancel, waker } => match cancel.as_mut().poll(cx) {
                    Poll::Ready(outcome) => {
                        Poll::Ready(outcome.unwrap_or(Err(JoinError::Cancelled)))
                    }
                    Poll::Pending => {
                        *state = State::Cancelling {
                            cancel,
                            waker: Some(remember(waker, cx)),
                        };
                        Poll::Pending
                    }
                },
                State::Done(outcome) => Poll::Ready(*outcome),
                // A waker panicked while the state was out of the lock, and the task was being cancelled.
                State::Busy => Poll::Ready(Err(JoinError::Cancelled)),
                State::Taken => {
                    unreachable!("`JoinHandle` checks that it has not returned its result")
                }
            }
        }

        pub(super) fn abort(&self) {
            let task = {
                let mut state = self.state.lock();
                match &*state {
                    // A finished task keeps its output and keeps reporting finished.
                    State::Running(task) if !task.is_finished() => {}
                    _ => return,
                }
                let State::Running(task) = std::mem::replace(&mut *state, State::Busy) else {
                    unreachable!("checked above");
                };
                task
            };
            // Cancelling wakes whoever awaits the handle, so it runs outside the lock. Polling `cancel` is what
            // requests the cancellation: its body does not run before. The awaiting task has been woken by then and
            // polls the handle again, which registers its own waker.
            let mut cancel = (self.cancel)(task);
            let polled = poll_with(cancel.as_mut(), None);
            *self.state.lock() = match polled {
                Poll::Ready(Some(outcome)) => State::Done(Box::new(outcome)),
                Poll::Ready(None) => State::Done(Box::new(Err(JoinError::Cancelled))),
                Poll::Pending => State::Cancelling {
                    cancel,
                    waker: None,
                },
            };
        }

        pub(super) fn is_finished(&self) -> bool {
            let (mut cancel, waker) = {
                let mut state = self.state.lock();
                match &*state {
                    State::Running(task) => return task.is_finished(),
                    State::Done(_) | State::Taken => return true,
                    State::Busy => return false,
                    State::Cancelling { .. } => {}
                }
                let State::Cancelling { cancel, waker } =
                    std::mem::replace(&mut *state, State::Busy)
                else {
                    unreachable!("checked above");
                };
                (cancel, waker)
            };
            // The cancelled task has finished once its future is dropped, which only polling the cancellation shows.
            let polled = poll_with(cancel.as_mut(), waker.as_ref());
            let mut state = self.state.lock();
            match polled {
                Poll::Ready(Some(outcome)) => *state = State::Done(Box::new(outcome)),
                Poll::Ready(None) => *state = State::Done(Box::new(Err(JoinError::Cancelled))),
                Poll::Pending => {
                    *state = State::Cancelling { cancel, waker };
                    return false;
                }
            }
            true
        }

        /// Lets the task run on without a handle.
        pub(super) fn detach(&mut self) {
            if let State::Running(task) = std::mem::replace(self.state.get_mut(), State::Taken) {
                task.detach();
            }
        }
    }

    /// The waker to keep for the next time the handle is polled: the same one when it still wakes the same task.
    fn remember(kept: Option<Waker>, cx: &Context<'_>) -> Waker {
        match kept {
            Some(waker) if waker.will_wake(cx.waker()) => waker,
            _ => cx.waker().clone(),
        }
    }

    /// Polls with `waker`, or with one that does nothing when the handle has not been polled since.
    fn poll_with<F: Future + ?Sized>(
        future: Pin<&mut F>,
        waker: Option<&Waker>,
    ) -> Poll<F::Output> {
        future.poll(&mut Context::from_waker(waker.unwrap_or(Waker::noop())))
    }
}
