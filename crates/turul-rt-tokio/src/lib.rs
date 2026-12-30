#![forbid(unsafe_code)]

//! The tokio backend for turul-rt-core, and the only crate that depends on tokio.
//!
//! It maps the turul-rt-core contract onto tokio's multi-thread and current-thread runtimes. No tokio type is public:
//! [`Runtime`] and the [`RuntimeHandle`] it returns are the surface.

use std::future::Future;
use std::io;
use std::panic::{AssertUnwindSafe, catch_unwind};

pub mod net;
mod options;

pub use options::Options;

use turul_rt_core::testing::{TestOptions, TestRuntime};
use turul_rt_core::{
    Backend, BlockingLimits, BlockingPool, BoxFuture, Duration, ErasedTask, Instant, RuntimeHandle,
    SystemTime,
};

/// Tokio's own limit on its blocking threads, which its name lookups and file operations use. Blocking jobs are given
/// threads beyond it, so that they never take one of those.
const TOKIO_BLOCKING_THREADS: usize = 512;

/// A tokio runtime with the I/O and timer drivers enabled (`enable_all`).
///
/// Dropping it discards the blocking jobs still waiting and waits for those running no longer than the shutdown grace,
/// unless it is dropped where a tokio runtime is current, where it waits for none.
///
/// It may be dropped anywhere. Dropped where a tokio runtime is current (in a task, a `block_on`, a blocking-pool
/// thread or a thread that has entered a handle, of this runtime or another), it is told to stop and is not waited for:
/// the tasks still pending are cancelled shortly after. Dropped anywhere else, the drop returns once they are, which in
/// a task of another backend holds that task's thread until then.
pub struct Runtime {
    /// Present until `drop` takes it.
    inner: Option<tokio::runtime::Runtime>,
    handle: RuntimeHandle,
    blocking: BlockingPool,
    settings: Vec<(&'static str, String)>,
}

/// Gives tokio's blocking pool room for `limits` and its idle threads the same life.
fn size_blocking(builder: &mut tokio::runtime::Builder, limits: &BlockingLimits) -> io::Result<()> {
    limits.check()?;
    builder
        .max_blocking_threads(TOKIO_BLOCKING_THREADS.saturating_add(limits.max_threads))
        .thread_keep_alive(limits.idle_timeout);
    Ok(())
}

fn no_workers() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        "a multi-thread runtime needs at least one worker thread",
    )
}

impl Runtime {
    /// A work-stealing runtime with `workers` worker threads.
    pub fn multi_thread(workers: usize) -> io::Result<Self> {
        Self::multi_thread_with(Options::new(), workers)
    }

    /// The same, set up as `options` say.
    pub fn multi_thread_with(options: Options, workers: usize) -> io::Result<Self> {
        if workers == 0 {
            return Err(no_workers());
        }
        let mut builder = tokio::runtime::Builder::new_multi_thread();
        builder.worker_threads(workers).enable_all();
        let built_with = options.apply(&mut builder, true)?;
        let limits = options.blocking.unwrap_or_default();
        size_blocking(&mut builder, &limits)?;
        let settings = built_with.report(workers, limits);
        Ok(Self::new(builder.build()?, limits, settings))
    }

    /// A single-threaded runtime, driven by [`Runtime::block_on`].
    pub fn current_thread() -> io::Result<Self> {
        Self::current_thread_with(Options::new())
    }

    /// The same, set up as `options` say.
    pub fn current_thread_with(options: Options) -> io::Result<Self> {
        let mut builder = tokio::runtime::Builder::new_current_thread();
        builder.enable_all();
        let built_with = options.apply(&mut builder, false)?;
        let limits = options.blocking.unwrap_or_default();
        size_blocking(&mut builder, &limits)?;
        let settings = built_with.report(0, limits);
        Ok(Self::new(builder.build()?, limits, settings))
    }

    fn new(
        inner: tokio::runtime::Runtime,
        mut limits: BlockingLimits,
        settings: Vec<(&'static str, String)>,
    ) -> Self {
        // Tokio keeps the idle threads, so the pool's runners end as soon as there is no job.
        limits.idle_timeout = Duration::ZERO;
        let tokio = inner.handle().clone();
        let blocking = BlockingPool::new(limits, move |work| {
            // Tokio panics where the system starts no thread and it has none. It may have queued the work by then,
            // which the pool ignores from the moment it is told.
            catch_unwind(AssertUnwindSafe(|| drop(tokio.spawn_blocking(work))))
                .map_err(|_| io::Error::other("tokio could not start a blocking thread"))
        });
        let handle = RuntimeHandle::new(TokioBackend {
            handle: inner.handle().clone(),
            blocking: blocking.clone(),
        });
        Self {
            inner: Some(inner),
            handle,
            blocking,
            settings,
        }
    }

    /// The settings it was built with, by name, for the evidence of a measurement. The names and values may change.
    #[doc(hidden)]
    #[must_use]
    pub fn settings(&self) -> Vec<(&'static str, String)> {
        self.settings.clone()
    }

    /// Shuts down as dropping the runtime does, waiting at most `grace` instead of as the drop would.
    ///
    /// Tokio has one wait for its workers and its blocking threads together, so `grace` bounds all of it: blocking jobs,
    /// tokio's own blocking work (name lookups, file operations, `tokio::task::spawn_blocking`) and the destructors of
    /// pending tasks. A grace shorter than those destructors take returns before they have finished. Inside a tokio
    /// context it does not wait at all.
    pub fn shutdown_timeout(mut self, grace: Duration) {
        self.blocking.set_shutdown_grace(grace);
        self.shut_down(true);
    }

    /// The handle for this runtime. Every call returns a clone of the same handle. Tasks spawned through it
    /// stop when this runtime is dropped.
    pub fn handle(&self) -> RuntimeHandle {
        self.handle.clone()
    }

    /// Drives `future` to completion on the calling thread. `RuntimeHandle::current()` returns this runtime's handle
    /// inside it, as it does inside spawned tasks.
    pub fn block_on<F: Future>(&self, future: F) -> F::Output {
        let _entered = self.handle.enter();
        self.inner
            .as_ref()
            .expect("only `drop` takes the runtime")
            .block_on(future)
    }
}

impl Runtime {
    /// `bounded`: the caller said how long to wait, whatever is running.
    fn shut_down(&mut self, bounded: bool) {
        self.blocking.close();
        let Some(inner) = self.inner.take() else {
            return;
        };
        // tokio panics when a runtime is dropped where the thread must not block, which is inside any of its tasks or
        // `block_on`, and gives no way to ask. So the drop does not wait wherever a tokio runtime is current; elsewhere
        // `inner` drops as tokio's runtime does, which waits for its blocking threads however long they take.
        if tokio::runtime::Handle::try_current().is_ok() {
            inner.shutdown_background();
        } else if bounded || self.blocking.is_busy() {
            // Tasks are cancelled first, so that a job waiting for one sees it go.
            inner.shutdown_timeout(self.blocking.shutdown_grace());
        }
    }
}

impl Drop for Runtime {
    fn drop(&mut self) {
        self.shut_down(false);
    }
}

impl TestRuntime for Runtime {
    fn new(options: &TestOptions) -> io::Result<Self> {
        let mut builder = match options.worker_threads {
            Some(workers) => {
                let mut builder = tokio::runtime::Builder::new_multi_thread();
                builder.worker_threads(workers);
                builder
            }
            None => tokio::runtime::Builder::new_current_thread(),
        };
        builder.enable_all();
        if options.start_paused {
            Self::pause(&mut builder, options)?;
        }
        let limits = BlockingLimits::default();
        size_blocking(&mut builder, &limits)?;
        let workers = options.worker_threads.unwrap_or(0);
        let settings = Options::new().report(workers, limits);
        Ok(Self::new(builder.build()?, limits, settings))
    }

    fn block_on<F: Future>(&self, future: F) -> F::Output {
        Self::block_on(self, future)
    }
}

impl Runtime {
    #[cfg(feature = "test-util")]
    fn pause(builder: &mut tokio::runtime::Builder, options: &TestOptions) -> io::Result<()> {
        if options.worker_threads.is_some() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "a paused clock needs a runtime that runs on the test thread, so `worker_threads` cannot be set",
            ));
        }
        builder.start_paused(true);
        Ok(())
    }

    #[cfg(not(feature = "test-util"))]
    fn pause(_: &mut tokio::runtime::Builder, _: &TestOptions) -> io::Result<()> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "`start_paused` needs the `test-util` feature of turul-rt-tokio",
        ))
    }
}

/// Moves a paused clock forward by `duration`. Timers that fall due in that span fire, in deadline order, before this
/// returns. Call it inside a runtime that was built with `start_paused`.
#[cfg(feature = "test-util")]
pub async fn advance(duration: turul_rt_core::Duration) {
    tokio::time::advance(duration).await;
}

struct TokioBackend {
    handle: tokio::runtime::Handle,
    blocking: BlockingPool,
}

/// Runs `job`, which blocks its thread, where the caller is, and has another thread take over the calling worker's
/// other work meanwhile (`tokio::task::block_in_place`).
///
/// On a current-thread runtime and outside any runtime there is no worker to hand on: `job` runs where it is, and
/// whatever shares the thread waits for it. Nothing else in the calling task runs until `job` returns, so it can
/// neither be cancelled nor time out meanwhile. The jobs are not counted against the blocking limits
/// ([`Options::blocking`]) and nothing refuses one. Work that may run on another thread belongs in
/// `RuntimeHandle::spawn_blocking`.
///
/// # Panics
///
/// Panics where tokio's does: in a task of a `LocalSet`.
pub fn block_in_place<T>(job: impl FnOnce() -> T) -> T {
    let handed_on = tokio::runtime::Handle::try_current()
        .is_ok_and(|handle| handle.runtime_flavor() == tokio::runtime::RuntimeFlavor::MultiThread);
    if handed_on {
        tokio::task::block_in_place(job)
    } else {
        job()
    }
}

/// Whether `handle` belongs to a runtime of this backend.
#[must_use]
pub fn is_backend_of(handle: &RuntimeHandle) -> bool {
    handle.backend::<TokioBackend>().is_some()
}

impl Backend for TokioBackend {
    fn spawn(&self, task: ErasedTask) {
        // The task reports its own result and is aborted through its own handle, so tokio's join handle is not kept.
        drop(self.handle.spawn(task));
    }

    fn blocking_pool(&self) -> Option<&BlockingPool> {
        Some(&self.blocking)
    }

    fn sleep_until(&self, deadline: Instant) -> BoxFuture<'static, ()> {
        // A tokio sleep binds to the runtime that is current when it is built, so build it inside this one.
        let _entered = self.handle.enter();
        Box::pin(tokio::time::sleep_until(tokio::time::Instant::from_std(
            deadline,
        )))
    }

    fn now(&self) -> Instant {
        tokio::time::Instant::now().into_std()
    }

    // Backend crates read the wall clock; clippy.toml forbids it elsewhere.
    #[allow(clippy::disallowed_methods)]
    fn wall_now(&self) -> SystemTime {
        SystemTime::now()
    }
}

#[cfg(test)]
mod block_in_place_tests {
    use super::{Runtime, block_in_place};

    #[test]
    fn a_worker_s_other_work_goes_on_while_the_job_blocks_its_thread() {
        let runtime = Runtime::multi_thread(1).expect("a runtime");
        let handle = runtime.handle();
        let blocking = handle.spawn({
            let handle = handle.clone();
            async move {
                let (ran, seen) = std::sync::mpsc::channel();
                let other = handle.spawn(async move { ran.send(()).expect("the job waits") });
                // Deadlocks, or times out, unless another thread takes over the only worker.
                let went = block_in_place(|| seen.recv_timeout(std::time::Duration::from_secs(10)));
                other.await.expect("the other task");
                went.is_ok()
            }
        });
        assert!(runtime.block_on(blocking).expect("the task"));
    }

    #[test]
    fn a_runtime_with_no_worker_to_hand_on_runs_the_job_where_it_is() {
        let runtime = Runtime::current_thread().expect("a runtime");
        assert_eq!(runtime.block_on(async { block_in_place(|| 7) }), 7);
        assert_eq!(block_in_place(|| 8), 8, "outside any runtime");
    }
}
