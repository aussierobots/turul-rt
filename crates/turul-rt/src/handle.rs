//! The runtime handle and the backend trait it wraps.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};

#[cfg(all(feature = "executor", not(any(loom, target_arch = "wasm32"))))]
use async_executor::Executor;

use crate::context;
use crate::marker::{BoxFuture, MaybeSend, MaybeSync};
use crate::scope::TaskScope;
use crate::task::{self, JoinError, JoinHandle};
use crate::time::{Duration, Elapsed, Instant, SystemTime};

/// A spawned task as a backend receives it: a future that carries its own handle, output, abort and panic handling.
pub type ErasedTask = BoxFuture<'static, ()>;

/// Implemented by backend crates. Object-safe: no generics and no `async fn`.
pub trait Backend: MaybeSend + MaybeSync + 'static {
    /// Runs `task` until it completes. A backend that stops before then drops the task, which its handle reports as
    /// cancelled.
    fn spawn(&self, task: ErasedTask);

    /// The executor that runs this backend's tasks, for a backend whose executor allocates the task record itself.
    /// When it returns one, [`RuntimeHandle::spawn`] spawns on it directly, so a spawn allocates once, and does not
    /// call [`Backend::spawn`]. A backend that returns `None`, the default, receives every task through
    /// [`Backend::spawn`], wrapped by `turul-rt`.
    ///
    /// Tasks hold their handle and the handle holds the backend, so a backend that stores the executor for good
    /// could never be dropped while a task is pending. It hands out a clone of a reference it can empty instead:
    /// on shutdown it returns `None` from then on, and dropping the last reference to the executor cancels the
    /// tasks it holds, which their handles report as cancelled. The executor must run what is spawned on it.
    #[cfg(all(feature = "executor", not(any(loom, target_arch = "wasm32"))))]
    fn executor(&self) -> Option<Arc<Executor<'static>>> {
        None
    }

    fn sleep_until(&self, deadline: Instant) -> BoxFuture<'static, ()>;
    fn now(&self) -> Instant;
    fn wall_now(&self) -> SystemTime;
}

/// The unit of runtime ownership. Cheap to clone; every clone drives the same backend.
#[derive(Clone)]
pub struct RuntimeHandle {
    backend: Arc<dyn Backend>,
}

impl RuntimeHandle {
    /// Wraps a backend. Backend crates call this; application code receives handles from them.
    pub fn new<B: Backend>(backend: B) -> Self {
        Self {
            backend: Arc::new(backend),
        }
    }

    /// The handle of the task being polled on this thread, else the process default. Panics if there is neither;
    /// [`RuntimeHandle::try_current`] reports that case instead.
    pub fn current() -> Self {
        Self::try_current().expect(
            "no turul-rt runtime: `RuntimeHandle::current` ran outside a spawned task and no default is set",
        )
    }

    /// The handle of the task being polled on this thread, else the process default, else `None`.
    pub fn try_current() -> Option<Self> {
        context::installed().or_else(context::default)
    }

    /// Sets the process default, which [`RuntimeHandle::current`] returns outside a spawned task. It is set once:
    /// a later call hands its handle back unused.
    pub fn set_default(handle: RuntimeHandle) -> Result<(), RuntimeHandle> {
        context::set_default(handle)
    }

    /// Makes this the current handle on the calling thread until the guard drops. Backends use it around their
    /// `block_on`, so the root future sees the handle as spawned tasks do.
    pub fn enter(&self) -> EnterGuard {
        EnterGuard {
            previous: context::install(Some(self.clone())),
            _not_send: std::marker::PhantomData,
        }
    }

    /// Spawns a task. Dropping the returned handle detaches the task, which keeps running.
    pub fn spawn<F>(&self, future: F) -> JoinHandle<F::Output>
    where
        F: Future + MaybeSend + 'static,
        F::Output: MaybeSend + 'static,
    {
        self.spawn_fallible(async move { Ok(future.await) })
    }

    /// Opens a task scope on this handle.
    pub fn scope(&self) -> TaskScope {
        TaskScope::new(self.clone())
    }

    /// Monotonic time, for deadlines, timeouts and elapsed time.
    pub fn now(&self) -> Instant {
        self.backend.now()
    }

    /// Wall-clock time, for values stored or sent elsewhere.
    pub fn wall_now(&self) -> SystemTime {
        self.backend.wall_now()
    }

    /// Completes at or after `deadline`.
    pub fn sleep_until(&self, deadline: Instant) -> Sleep {
        Sleep(self.backend.sleep_until(deadline))
    }

    /// Runs `future` for at most `duration` of the runtime's clock. The future is dropped if it has not finished by then.
    pub async fn timeout<F: Future>(
        &self,
        duration: Duration,
        future: F,
    ) -> Result<F::Output, Elapsed> {
        let mut sleep = self.sleep_until(self.now() + duration);
        let mut future = std::pin::pin!(future);
        std::future::poll_fn(|cx| {
            if let Poll::Ready(output) = future.as_mut().poll(cx) {
                return Poll::Ready(Ok(output));
            }
            if Pin::new(&mut sleep).poll(cx).is_ready() {
                return Poll::Ready(Err(Elapsed));
            }
            Poll::Pending
        })
        .await
    }

    /// Spawns a task whose result may be an error imposed by the caller (a scope's cancellation).
    pub(crate) fn spawn_fallible<T, Fut>(&self, future: Fut) -> JoinHandle<T>
    where
        T: MaybeSend + 'static,
        Fut: Future<Output = Result<T, JoinError>> + MaybeSend + 'static,
    {
        #[cfg(all(feature = "executor", not(any(loom, target_arch = "wasm32"))))]
        if let Some(executor) = self.backend.executor() {
            return task::spawn_on(&executor, self, future);
        }
        let (task, join) = task::new(self, future);
        self.backend.spawn(task);
        join
    }
}

impl std::fmt::Debug for RuntimeHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RuntimeHandle").finish_non_exhaustive()
    }
}

/// Two handles are equal when one is a clone of the other.
impl PartialEq for RuntimeHandle {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.backend, &other.backend)
    }
}

impl Eq for RuntimeHandle {}

/// Returned by [`RuntimeHandle::enter`]. Dropping it restores the handle that was current before.
#[must_use = "the handle is current only while the guard is alive"]
pub struct EnterGuard {
    previous: Option<RuntimeHandle>,
    // The slot it restores belongs to one thread, so the guard stays on it. Guards drop in the reverse order of
    // their creation.
    _not_send: std::marker::PhantomData<*const ()>,
}

impl Drop for EnterGuard {
    fn drop(&mut self) {
        context::install(self.previous.take());
    }
}

/// Future returned by [`RuntimeHandle::sleep_until`].
pub struct Sleep(BoxFuture<'static, ()>);

impl Future for Sleep {
    type Output = ();

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        self.0.as_mut().poll(cx)
    }
}
