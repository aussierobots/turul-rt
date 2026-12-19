//! The runtime handle and the backend trait it wraps.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};

use crate::marker::{BoxFuture, MaybeSend, MaybeSync};
use crate::scope::TaskScope;
use crate::task::{JoinError, JoinHandle};
use crate::time::{Instant, SystemTime};

/// A spawned task as a backend receives it: a boxed future that already sends its own output.
pub type ErasedTask = BoxFuture<'static, ()>;

/// A backend's handle on one spawned task.
pub trait RawTask: MaybeSend {
    /// Requests cancellation. The task is dropped at its next poll boundary.
    fn abort(&self);

    /// Reports how the task ended. Consulted only when the task produced no output.
    fn poll_end(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), JoinError>>;
}

/// Implemented by backend crates. Object-safe: no generics and no `async fn`.
pub trait Backend: MaybeSend + MaybeSync + 'static {
    fn spawn(&self, task: ErasedTask) -> Box<dyn RawTask>;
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

    /// Spawns a task whose result may be an error imposed by the caller (a scope's cancellation).
    pub(crate) fn spawn_fallible<T, Fut>(&self, future: Fut) -> JoinHandle<T>
    where
        T: MaybeSend + 'static,
        Fut: Future<Output = Result<T, JoinError>> + MaybeSend + 'static,
    {
        let (tx, rx) = futures_channel::oneshot::channel();
        let task: ErasedTask = Box::pin(async move {
            // A detached handle has dropped `rx`; the output is then discarded.
            let _ = tx.send(future.await);
        });
        JoinHandle::new(rx, self.backend.spawn(task))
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
