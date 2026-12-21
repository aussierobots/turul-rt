//! The native backend for turul-rt, on `async-executor` and `async-io`, with no tokio dependency.
//!
//! [`Runtime`] runs tasks on worker threads (or on the thread that calls [`Runtime::block_on`]) and lends its
//! executor to `turul-rt`, so a spawn allocates once. Timers and sockets come from `async-io`. No unsafe code is
//! needed; the crate forbids it like the others.
//!
//! The feature `candidates` adds schedulers to measure against that one, chosen when a runtime starts: see
//! `Candidate`. Without it there is only the reference.

#![forbid(unsafe_code)]

use std::future::Future;
#[cfg(feature = "candidates")]
use std::future::poll_fn;
use std::io;
#[cfg(feature = "candidates")]
use std::pin::pin;
use std::sync::{Arc, Mutex, PoisonError};
#[cfg(feature = "candidates")]
use std::task::Poll;
use std::thread::{self, JoinHandle};

use async_executor::Executor as ReferenceExecutor;
#[cfg(feature = "candidates")]
use turul_rt::Lent;
use turul_rt::testing::{TestOptions, TestRuntime};
use turul_rt::{Backend, BoxFuture, ErasedTask, Instant, RuntimeHandle, SystemTime};
#[cfg(feature = "candidates")]
use turul_rt_executor::Executor;

pub mod net;

/// The reference executor behind its backend. Shutdown takes it away, which cancels every task still pending.
type Slot = Mutex<Option<Arc<ReferenceExecutor<'static>>>>;

/// A scheduler a runtime can run on. The reference is the default; the others exist to be measured against it and
/// are chosen only by a test or a benchmark, either with [`Runtime::multi_thread_with`] or through the environment
/// variable `TURUL_RT_NATIVE_CANDIDATE`, which names a candidate as [`Candidate::name`] spells it.
#[cfg(feature = "candidates")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Candidate {
    /// `async-executor`, with each task carrying a handle to its runtime.
    Reference,
    /// The first-party executor, with each task carrying a handle to its runtime.
    Borrowed,
    /// The first-party executor, with each worker making the runtime current once and tasks carrying nothing.
    WorkerLocal,
    /// `Borrowed`, with a slot for each worker that any worker can take from.
    BorrowedSlots,
    /// `WorkerLocal`, with a slot for each worker that any worker can take from.
    WorkerLocalSlots,
}

#[cfg(feature = "candidates")]
impl Candidate {
    pub const ALL: [Self; 5] = [
        Self::Reference,
        Self::Borrowed,
        Self::WorkerLocal,
        Self::BorrowedSlots,
        Self::WorkerLocalSlots,
    ];

    /// The name the environment variable and benchmark reports use.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Reference => "reference",
            Self::Borrowed => "borrowed",
            Self::WorkerLocal => "worker-local",
            Self::BorrowedSlots => "borrowed-slots",
            Self::WorkerLocalSlots => "worker-local-slots",
        }
    }

    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|candidate| candidate.name() == name)
    }

    /// The candidate `TURUL_RT_NATIVE_CANDIDATE` names, or the reference when it is not set.
    pub fn from_env() -> io::Result<Self> {
        match std::env::var("TURUL_RT_NATIVE_CANDIDATE") {
            Ok(name) => Self::parse(&name).ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("TURUL_RT_NATIVE_CANDIDATE names no candidate: {name:?}"),
                )
            }),
            Err(std::env::VarError::NotPresent) => Ok(Self::Reference),
            Err(error) => Err(io::Error::new(io::ErrorKind::InvalidInput, error)),
        }
    }

    fn engine(self, workers: usize) -> Engine {
        match self {
            Self::Reference => Engine::reference(),
            Self::Borrowed => Engine::own(workers, false, false),
            Self::WorkerLocal => Engine::own(workers, true, false),
            Self::BorrowedSlots => Engine::own(workers, false, true),
            Self::WorkerLocalSlots => Engine::own(workers, true, true),
        }
    }
}

/// What runs the tasks of one runtime.
#[derive(Clone)]
enum Engine {
    Reference(Arc<Slot>),
    /// `scoped`: the workers make the runtime current, so that tasks carry no handle.
    #[cfg(feature = "candidates")]
    Own {
        executor: Arc<Executor>,
        scoped: bool,
    },
}

impl Engine {
    fn reference() -> Self {
        Self::Reference(Arc::new(Mutex::new(Some(Arc::new(
            ReferenceExecutor::new(),
        )))))
    }

    #[cfg(feature = "candidates")]
    fn own(workers: usize, scoped: bool, slots: bool) -> Self {
        let executor = match (workers, slots) {
            (0, _) => Executor::new(1),
            (_, false) => Executor::with_local_queues(workers),
            (_, true) => Executor::with_stealable_slots(workers),
        };
        Self::Own {
            executor: Arc::new(executor),
            scoped,
        }
    }
}

fn reference_executor(slot: &Slot) -> Option<Arc<ReferenceExecutor<'static>>> {
    slot.lock().unwrap_or_else(PoisonError::into_inner).clone()
}

struct NativeBackend(Engine);

impl Backend for NativeBackend {
    // The wrapped form reaches a backend only once its executor has gone, and a stopped backend drops what it is
    // given.
    fn spawn(&self, task: ErasedTask) {
        drop(task);
    }

    #[cfg(feature = "candidates")]
    fn executor(&self) -> Option<Lent<'_>> {
        match &self.0 {
            Engine::Own { executor, scoped } => Some(Lent {
                executor,
                scoped: *scoped,
            }),
            Engine::Reference(_) => None,
        }
    }

    fn reference_executor(&self) -> Option<Arc<ReferenceExecutor<'static>>> {
        match &self.0 {
            Engine::Reference(slot) => reference_executor(slot),
            #[cfg(feature = "candidates")]
            Engine::Own { .. } => None,
        }
    }

    fn sleep_until(&self, deadline: Instant) -> BoxFuture<'static, ()> {
        Box::pin(async move {
            async_io::Timer::at(deadline).await;
        })
    }

    #[allow(clippy::disallowed_methods)]
    fn now(&self) -> Instant {
        Instant::now()
    }

    // Backend crates read the wall clock; clippy.toml forbids it elsewhere.
    #[allow(clippy::disallowed_methods)]
    fn wall_now(&self) -> SystemTime {
        SystemTime::now()
    }
}

/// What one worker thread does until `stopped` closes.
#[cfg_attr(not(feature = "candidates"), allow(unused_variables))]
fn work(engine: &Engine, handle: &RuntimeHandle, stopped: async_channel::Receiver<()>) {
    match engine {
        Engine::Reference(slot) => {
            let executor = reference_executor(slot).expect("the runtime has not been shut down");
            async_io::block_on(executor.run(async move {
                let _ = stopped.recv().await;
            }));
        }
        #[cfg(feature = "candidates")]
        Engine::Own { executor, scoped } => {
            let _entered = scoped.then(|| handle.enter());
            async_io::block_on(async {
                let mut run = pin!(executor.run());
                let mut stop = pin!(stopped.recv());
                poll_fn(|cx| {
                    if stop.as_mut().poll(cx).is_ready() {
                        return Poll::Ready(());
                    }
                    run.as_mut().poll(cx)
                })
                .await;
            });
        }
    }
}

/// A native runtime: worker threads that run an executor, or no workers and an executor that runs inside
/// [`Runtime::block_on`].
pub struct Runtime {
    handle: RuntimeHandle,
    engine: Engine,
    stop: async_channel::Sender<()>,
    workers: Vec<JoinHandle<()>>,
}

impl Runtime {
    /// A runtime with `workers` threads. Zero workers is the current-thread form.
    #[allow(clippy::disallowed_methods)]
    fn start(engine: Engine, workers: usize) -> io::Result<Self> {
        let handle = RuntimeHandle::new(NativeBackend(engine.clone()));
        let (stop, stopped) = async_channel::bounded::<()>(1);
        let mut threads = Vec::with_capacity(workers);
        for index in 0..workers {
            let (engine, handle, stopped) = (engine.clone(), handle.clone(), stopped.clone());
            let worker = thread::Builder::new()
                .name(format!("turul-rt-native-{index}"))
                .spawn(move || work(&engine, &handle, stopped))?;
            threads.push(worker);
        }
        Ok(Self {
            handle,
            engine,
            stop,
            workers: threads,
        })
    }

    #[cfg(feature = "candidates")]
    fn default_engine(workers: usize) -> io::Result<Engine> {
        Ok(Candidate::from_env()?.engine(workers))
    }

    #[cfg(not(feature = "candidates"))]
    #[allow(clippy::unnecessary_wraps)]
    fn default_engine(_workers: usize) -> io::Result<Engine> {
        Ok(Engine::reference())
    }

    /// A runtime on `workers` threads (at least one).
    pub fn multi_thread(workers: usize) -> io::Result<Self> {
        let workers = workers.max(1);
        Self::start(Self::default_engine(workers)?, workers)
    }

    /// A runtime whose tasks run on the thread that calls [`Runtime::block_on`], while it is blocked there.
    pub fn current_thread() -> io::Result<Self> {
        Self::start(Self::default_engine(0)?, 0)
    }

    /// A runtime on `workers` threads (at least one) on the scheduler `candidate`.
    #[cfg(feature = "candidates")]
    pub fn multi_thread_with(candidate: Candidate, workers: usize) -> io::Result<Self> {
        let workers = workers.max(1);
        Self::start(candidate.engine(workers), workers)
    }

    /// A current-thread runtime on the scheduler `candidate`.
    #[cfg(feature = "candidates")]
    pub fn current_thread_with(candidate: Candidate) -> io::Result<Self> {
        Self::start(candidate.engine(0), 0)
    }

    pub fn handle(&self) -> RuntimeHandle {
        self.handle.clone()
    }

    /// Drives `future` to completion on the calling thread. `RuntimeHandle::current()` returns this runtime's handle
    /// inside it.
    pub fn block_on<F: Future>(&self, future: F) -> F::Output {
        let _entered = self.handle.enter();
        if !self.workers.is_empty() {
            return async_io::block_on(future);
        }
        match &self.engine {
            Engine::Reference(slot) => {
                let executor =
                    reference_executor(slot).expect("the runtime has not been shut down");
                async_io::block_on(executor.run(future))
            }
            #[cfg(feature = "candidates")]
            Engine::Own { executor, .. } => {
                let mut run = pin!(executor.run());
                let mut future = pin!(future);
                async_io::block_on(poll_fn(|cx| {
                    if let Poll::Ready(value) = future.as_mut().poll(cx) {
                        return Poll::Ready(value);
                    }
                    let _ = run.as_mut().poll(cx);
                    Poll::Pending
                }))
            }
        }
    }

    /// Stops the workers and drops the executor, which cancels every task still pending.
    pub fn shutdown(&mut self) {
        match &self.engine {
            Engine::Reference(slot) => {
                // The executor is dropped after the lock is released: dropping it runs the destructors of the tasks it
                // holds, and a destructor may spawn, which takes the lock.
                let executor = slot.lock().unwrap_or_else(PoisonError::into_inner).take();
                drop(executor);
                self.stop.close();
                self.join_workers();
            }
            #[cfg(feature = "candidates")]
            Engine::Own { executor, .. } => {
                let executor = Arc::clone(executor);
                // Workers stop first, so that no task runs once the executor drops the ones it holds.
                self.stop.close();
                self.join_workers();
                executor.shutdown();
            }
        }
    }

    fn join_workers(&mut self) {
        for worker in self.workers.drain(..) {
            // A worker that panicked has already reported it; shutdown must still finish.
            let _ = worker.join();
        }
    }
}

impl Drop for Runtime {
    fn drop(&mut self) {
        self.shutdown();
    }
}

impl TestRuntime for Runtime {
    fn new(options: &TestOptions) -> io::Result<Self> {
        if options.start_paused {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "the native backend has no paused clock",
            ));
        }
        match options.worker_threads {
            Some(workers) => Self::multi_thread(workers),
            None => Self::current_thread(),
        }
    }

    fn block_on<F: Future>(&self, future: F) -> F::Output {
        Self::block_on(self, future)
    }
}
