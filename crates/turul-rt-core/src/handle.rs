//! The runtime handle and the backend trait it wraps.

use std::any::Any;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};

#[cfg(all(feature = "executor", not(any(loom, target_arch = "wasm32"))))]
use turul_rt_executor::Executor;

use crate::blocking::SpawnBlockingError;
#[cfg(not(target_arch = "wasm32"))]
use crate::blocking::{BlockingPool, Grant, Job};
use crate::cancel::CancellationToken;
use crate::class::{TaskBuilder, TaskClass};
use crate::context;
use crate::marker::{BoxFuture, MaybeSend, MaybeSync};
use crate::reserve::{Places, Reservation, ReservationsFull};
use crate::scope::TaskScope;
use crate::task::{self, JoinError, JoinHandle};
use crate::time::{Duration, Elapsed, Instant, SystemTime};

/// A spawned task as a backend receives it: a future that carries its own handle, output, abort and panic handling.
pub type ErasedTask = BoxFuture<'static, ()>;

/// A first-party executor that a backend lends, and what its threads do for the tasks on it.
#[cfg(all(feature = "executor", not(any(loom, target_arch = "wasm32"))))]
pub struct Lent<'a> {
    pub executor: &'a Executor,
    /// Whether every thread that polls the executor's tasks has the runtime current already (see [`Backend::executor`]),
    /// so that a task carries no handle of its own. A backend that cannot promise that leaves it false, and each task
    /// then holds a handle and makes it current around each poll.
    pub scoped: bool,
}

/// Implemented by backend crates. Object-safe: no generics and no `async fn`.
pub trait Backend: Any + MaybeSend + MaybeSync {
    /// Runs `task` until it completes. A backend that stops before then drops the task, which its handle reports as
    /// cancelled.
    fn spawn(&self, task: ErasedTask);

    /// The executor that runs this backend's tasks, for a backend whose executor allocates the task record itself.
    /// When it returns one, [`RuntimeHandle::spawn`] spawns on it directly, so a spawn allocates once, and does not
    /// call [`Backend::spawn`]. A backend that returns `None`, the default, receives every task through
    /// [`Backend::spawn`], wrapped by `turul-rt-core`.
    ///
    /// The backend owns the executor and lends it, to one [`RuntimeHandle::new`] only, which asks for it once. Every thread that
    /// polls the executor's tasks has the runtime current, which a backend arranges with [`RuntimeHandle::enter`]
    /// around its workers and around anything that ticks the executor; a task carries no handle of its own. A task
    /// that the executor discards is destroyed with the runtime current whichever thread does it, so a destructor that
    /// calls [`RuntimeHandle::current`] sees its own runtime; once the last handle is gone there is no runtime to see,
    /// and none but the process default is current. Shutdown drops every task the executor holds, which
    /// their handles report as cancelled, and a spawn after shutdown drops its task at once. The executor must run
    /// what is spawned on it.
    #[cfg(all(feature = "executor", not(any(loom, target_arch = "wasm32"))))]
    fn executor(&self) -> Option<Lent<'_>> {
        None
    }

    /// The `async-executor` that runs this backend's tasks, for the backend that is the reference the first-party
    /// executor is measured against. It is used like [`Backend::executor`], with the task carrying its handle. A
    /// backend that lends both gets the first-party one.
    #[cfg(all(feature = "reference-executor", not(any(loom, target_arch = "wasm32"))))]
    fn reference_executor(&self) -> Option<std::sync::Arc<async_executor::Executor<'static>>> {
        None
    }

    /// A second executor, for [`TaskClass::Cpu`] tasks, on threads that serve no I/O. It is lent as
    /// [`Backend::executor`] is, and its threads keep the same promises.
    #[cfg(all(feature = "executor", not(any(loom, target_arch = "wasm32"))))]
    fn compute_executor(&self) -> Option<Lent<'_>> {
        None
    }

    /// An executor for [`TaskClass::Control`] tasks, on threads that run nothing else. It is lent as
    /// [`Backend::executor`] is, and its threads keep the same promises.
    #[cfg(all(feature = "executor", not(any(loom, target_arch = "wasm32"))))]
    fn control_executor(&self) -> Option<Lent<'_>> {
        None
    }

    /// Whether tasks of `class` are treated apart from ordinary ones. [`TaskClass::User`] is the ordinary one.
    fn schedules(&self, class: TaskClass) -> bool {
        let _ = class;
        false
    }

    fn sleep_until(&self, deadline: Instant) -> BoxFuture<'static, ()>;
    fn now(&self) -> Instant;

    /// The pool that runs this backend's blocking jobs, or `None` where it has no thread for them.
    #[cfg(not(target_arch = "wasm32"))]
    fn blocking_pool(&self) -> Option<&BlockingPool> {
        None
    }
    fn wall_now(&self) -> SystemTime;
}

/// A task that the executor discards is destroyed with its runtime current, on whichever thread finds the executor
/// closed. The executor holds the backend weakly: the backend owns the executor.
#[cfg(all(feature = "executor", not(any(loom, target_arch = "wasm32"))))]
fn discard_with_runtime(shared: &Arc<Shared<dyn Backend>>, executor: &Executor) {
    let weak = Arc::downgrade(shared);
    let first = executor.on_discard(move |runnable| match weak.upgrade() {
        Some(shared) => {
            let _entered = RuntimeHandle { shared }.enter();
            drop(runnable);
        }
        None => {
            // The runtime is gone. No handle is current while the future drops, so that it does not see the runtime
            // of whatever thread found the executor closed.
            let _none = EnterGuard {
                previous: context::install(None),
                _not_send: std::marker::PhantomData,
            };
            drop(runnable);
        }
    });
    assert!(first, "an executor is lent by one backend");
}

/// The unit of runtime ownership. Cheap to clone; every clone drives the same backend.
#[derive(Clone)]
pub struct RuntimeHandle {
    shared: Arc<Shared<dyn Backend>>,
}

/// What every clone of one handle shares. It is one allocation, so a clone counts one reference.
struct Shared<B: ?Sized> {
    places: Places,
    backend: B,
}

impl RuntimeHandle {
    /// Wraps a backend. Backend crates call this; application code receives handles from them.
    pub fn new<B: Backend>(backend: B) -> Self {
        let shared: Arc<Shared<dyn Backend>> = Arc::new(Shared {
            places: Places::unlimited(),
            backend,
        });
        #[cfg(all(feature = "executor", not(any(loom, target_arch = "wasm32"))))]
        for lent in [
            shared.backend.executor(),
            shared.backend.compute_executor(),
            shared.backend.control_executor(),
        ]
        .into_iter()
        .flatten()
        {
            discard_with_runtime(&shared, lent.executor);
        }
        Self { shared }
    }

    /// The handle of the task being polled on this thread, else the process default. Panics if there is neither;
    /// [`RuntimeHandle::try_current`] reports that case instead.
    pub fn current() -> Self {
        Self::try_current().expect(
            "no turul-rt runtime: `RuntimeHandle::current` ran outside a spawned task and no default is set",
        )
    }

    /// The backend behind this handle, if it is a `B`. Code that has a part only for one backend asks for it by type.
    #[must_use]
    pub fn backend<B: Backend>(&self) -> Option<&B> {
        let backend: &dyn Any = &self.shared.backend;
        backend.downcast_ref()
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
        self.spawn_fallible(TaskClass::User, async move { Ok(future.await) })
    }

    /// A task to spawn with what is said about it, such as its [`TaskClass`].
    pub fn task(&self) -> TaskBuilder<'_> {
        TaskBuilder::new(self)
    }

    /// Whether this runtime's backend treats tasks of `class` apart from ordinary ones.
    #[must_use]
    pub fn schedules(&self, class: TaskClass) -> bool {
        self.shared.backend.schedules(class)
    }

    /// Sets how many reservations may be held on this runtime at once. It is set once, so that no part of a program
    /// raises another's limit: a later call changes nothing and returns false.
    pub fn limit_reservations(&self, max: usize) -> bool {
        self.shared.places.limit(max)
    }

    /// Takes one of the runtime's places for a piece of work, or says at once that every one is taken. Reserve before
    /// accepting the work, and spawn [`Reservation::hold`] of it. `spawn` itself is neither counted nor refused.
    pub fn try_reserve(&self) -> Result<Reservation, ReservationsFull> {
        self.shared.places.take()
    }

    /// Runs `job`, synchronous work that may block, on a thread kept for it and never on a worker. A job over the
    /// runtime's [limits](BlockingLimits) is refused at once. A job that has started is not stopped by anything:
    /// [`JoinHandle::abort`] then changes nothing, and the handle reports what the job did.
    pub fn spawn_blocking<F, R>(&self, job: F) -> Result<JoinHandle<R>, SpawnBlockingError>
    where
        F: FnOnce() -> R + MaybeSend + 'static,
        R: MaybeSend + 'static,
    {
        self.blocking_job(None, job)
    }

    /// A blocking job that `token`'s cancellation stops while it waits.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn blocking_job<F, R>(
        &self,
        token: Option<CancellationToken>,
        job: F,
    ) -> Result<JoinHandle<R>, SpawnBlockingError>
    where
        F: FnOnce() -> R + Send + 'static,
        R: Send + 'static,
    {
        let pool = self
            .shared
            .backend
            .blocking_pool()
            .ok_or(SpawnBlockingError::Unsupported)?;
        let granted = Grant::default();
        let grant = std::sync::Arc::clone(&granted);
        let mut cancelled = token.map(|token| token.cancelled());
        let mut job = Some(job);
        let (task, join) = task::new(
            self,
            std::future::poll_fn(move |cx| {
                // Taken first, so that the place is given up however this poll ends.
                let place = grant
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .take();
                if let Some(cancelled) = &mut cancelled
                    && Pin::new(cancelled).poll(cx).is_ready()
                {
                    return Poll::Ready(Err(JoinError::Cancelled));
                }
                let Some(_place) = place else {
                    return Poll::Pending;
                };
                let job = job.take().expect("a job is polled to its end once");
                Poll::Ready(Ok(job()))
            }),
        );
        pool.submit(Job::new(task, granted))?;
        Ok(join)
    }

    #[cfg(target_arch = "wasm32")]
    pub(crate) fn blocking_job<F, R>(
        &self,
        _token: Option<CancellationToken>,
        _job: F,
    ) -> Result<JoinHandle<R>, SpawnBlockingError> {
        Err(SpawnBlockingError::Unsupported)
    }

    /// Opens a task scope on this handle.
    pub fn scope(&self) -> TaskScope {
        TaskScope::new(self.clone())
    }

    /// Monotonic time, for deadlines, timeouts and elapsed time.
    pub fn now(&self) -> Instant {
        self.shared.backend.now()
    }

    /// Wall-clock time, for values stored or sent elsewhere.
    pub fn wall_now(&self) -> SystemTime {
        self.shared.backend.wall_now()
    }

    /// Completes at or after `deadline`.
    pub fn sleep_until(&self, deadline: Instant) -> Sleep {
        Sleep(self.shared.backend.sleep_until(deadline))
    }

    /// Completes once `duration` of the runtime's clock has passed since the call. A duration too long to add to the
    /// clock does not pass in the life of a process.
    pub fn sleep(&self, duration: Duration) -> Sleep {
        // Far enough that no process sees it, near enough that every clock can hold it.
        const FAR: Duration = Duration::from_secs(30 * 365 * 24 * 60 * 60);
        let now = self.now();
        self.sleep_until(now.checked_add(duration).unwrap_or_else(|| now + FAR))
    }

    /// Runs `future` for at most `duration` of the runtime's clock. The future is dropped if it has not finished by then.
    pub async fn timeout<F: Future>(
        &self,
        duration: Duration,
        future: F,
    ) -> Result<F::Output, Elapsed> {
        // A duration too long to add to the clock is no limit.
        let deadline = self.now().checked_add(duration);
        // Asked of the backend only once the future has to wait: most are ready at once.
        let mut sleep: Option<Sleep> = None;
        let mut future = std::pin::pin!(future);
        std::future::poll_fn(|cx| {
            if let Poll::Ready(output) = future.as_mut().poll(cx) {
                return Poll::Ready(Ok(output));
            }
            let Some(deadline) = deadline else {
                return Poll::Pending;
            };
            let sleep = sleep.get_or_insert_with(|| self.sleep_until(deadline));
            if Pin::new(sleep).poll(cx).is_ready() {
                return Poll::Ready(Err(Elapsed));
            }
            Poll::Pending
        })
        .await
    }

    /// Spawns a task whose result may be an error imposed by the caller (a scope's cancellation).
    pub(crate) fn spawn_fallible<T, Fut>(&self, class: TaskClass, future: Fut) -> JoinHandle<T>
    where
        T: MaybeSend + 'static,
        Fut: Future<Output = Result<T, JoinError>> + MaybeSend + 'static,
    {
        #[cfg(all(feature = "executor", not(any(loom, target_arch = "wasm32"))))]
        if let Some(lent) = match class {
            TaskClass::Cpu => self
                .shared
                .backend
                .compute_executor()
                .or_else(|| self.shared.backend.executor()),
            TaskClass::Control => self
                .shared
                .backend
                .control_executor()
                .or_else(|| self.shared.backend.executor()),
            _ => self.shared.backend.executor(),
        } {
            return task::spawn_on(lent.executor, self, lent.scoped, future);
        }
        #[cfg(all(feature = "reference-executor", not(any(loom, target_arch = "wasm32"))))]
        if let Some(executor) = self.shared.backend.reference_executor() {
            return task::spawn_on_reference(&executor, self, future);
        }
        // Where there is one executor or none, every class runs alike.
        let _ = class;
        let (task, join) = task::new(self, future);
        self.shared.backend.spawn(task);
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
        Arc::ptr_eq(&self.shared, &other.shared)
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
