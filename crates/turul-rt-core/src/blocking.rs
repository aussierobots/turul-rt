//! Synchronous work on threads that may block: its limits, the error of spawning it, and the pool that runs it.
//!
//! The pool is one definition for every backend that has threads. It keeps the waiting jobs itself and asks its
//! backend only for a thread to run them on, so its limits hold whatever else shares those threads, a cancelled
//! waiting job leaves at once, and a job that was refused is in no queue to run later.

use thiserror::Error;

use crate::time::Duration;

/// Why a blocking job was not accepted. The job has been dropped.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum SpawnBlockingError {
    /// The backend has no thread for blocking work.
    #[error("this runtime has no threads for blocking work")]
    Unsupported,
    /// Every place is taken by a job that runs or waits.
    #[error("{max} blocking jobs are already running or waiting")]
    Full { max: usize },
    /// The system would start no thread and there is none to run the job.
    #[error("no thread could be started for blocking work")]
    NoThread(#[source] std::io::Error),
}

/// The limits of a runtime's blocking work. The defaults are starting values, not measured ones.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct BlockingLimits {
    /// Jobs that run at once, each on a thread of its own. At least one.
    pub max_threads: usize,
    /// Jobs that may wait beyond those. `max_threads + max_waiting_jobs` are accepted and unfinished at once.
    pub max_waiting_jobs: usize,
    /// How long a thread with no job is kept.
    pub idle_timeout: Duration,
    /// How long shutting the runtime down waits for running jobs. Waiting ends then; the jobs do not.
    pub shutdown_grace: Duration,
}

impl Default for BlockingLimits {
    fn default() -> Self {
        Self {
            max_threads: 64,
            max_waiting_jobs: 256,
            idle_timeout: Duration::from_secs(10),
            shutdown_grace: Duration::from_secs(30),
        }
    }
}

impl BlockingLimits {
    /// Refuses limits under which no job could run.
    pub fn check(&self) -> std::io::Result<()> {
        if self.max_threads == 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "a runtime needs at least one blocking thread",
            ));
        }
        Ok(())
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub use pool::BlockingPool;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) use pool::{Grant, Job};

#[cfg(not(target_arch = "wasm32"))]
mod pool {
    use std::cell::Cell;
    use std::collections::BTreeMap;
    use std::io;
    use std::sync::PoisonError;
    use std::task::{Context, Wake, Waker};

    #[cfg(loom)]
    use loom::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    #[cfg(loom)]
    use loom::sync::{Condvar, Mutex, MutexGuard};
    #[cfg(not(loom))]
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    #[cfg(not(loom))]
    use std::sync::{Condvar, Mutex, MutexGuard};

    use std::sync::{Arc, Weak};

    use super::{BlockingLimits, SpawnBlockingError};
    use crate::handle::ErasedTask;
    use crate::time::Duration;

    /// Starts a thread that runs `work`, or says why it could not.
    type Start = dyn Fn(Box<dyn FnOnce() + Send>) -> io::Result<()> + Send + Sync;

    /// Where a job finds the place it runs in, once a thread has it. The job's future takes the place and drops it as
    /// it ends, so the place is free before the handle has the result.
    pub(crate) type Grant = std::sync::Arc<std::sync::Mutex<Option<Place>>>;

    /// One of the running places.
    pub(crate) struct Place(Arc<Inner>);

    impl Drop for Place {
        fn drop(&mut self) {
            self.0.lock().running -= 1;
            self.0.done.notify_all();
        }
    }

    /// A job as the pool holds it: a future that is `Pending` until it is granted a place, and then completes on that
    /// poll by running the work. Polled before that, it registers for its abort and its scope's cancellation.
    /// Dropping it reports `Cancelled`.
    pub(crate) struct Job {
        task: ErasedTask,
        granted: Option<Grant>,
    }

    impl Job {
        pub(crate) fn new(task: ErasedTask, granted: Grant) -> Self {
            Self {
                task,
                granted: Some(granted),
            }
        }

        fn poll(&mut self, waker: &Waker) -> bool {
            self.task
                .as_mut()
                .poll(&mut Context::from_waker(waker))
                .is_ready()
        }
    }

    #[derive(Default)]
    struct State {
        /// The jobs waiting for a thread, in the order they were accepted.
        waiting: BTreeMap<u64, Job>,
        /// Jobs cancelled while they waited, to be destroyed by a thread of the pool.
        cancelled: Vec<Job>,
        running: usize,
        /// Threads that run jobs, those still being started included.
        threads: usize,
        /// Those of them known to have started. Only these are relied on by a job that starts none of its own.
        started: usize,
        idle: usize,
        /// Whether a thread has been started only to destroy cancelled jobs.
        cleaning: bool,
        closed: bool,
    }

    struct Inner {
        state: Mutex<State>,
        /// Signalled when there is something for a thread to do.
        work: Condvar,
        /// Signalled when a job ends.
        done: Condvar,
        /// Signalled when a thread has started, or could not be.
        start_known: Condvar,
        next: AtomicU64,
        limits: BlockingLimits,
        grace: Mutex<Duration>,
        start: Box<Start>,
    }

    thread_local! {
        /// The pool whose job this thread is running, as an address, or zero.
        static RUNNING_FOR: Cell<usize> = const { Cell::new(0) };
    }

    /// The waker a waiting job registers: its abort or its scope's cancellation takes it out of the queue.
    struct Cancel {
        pool: Weak<Inner>,
        id: u64,
        woken: AtomicBool,
    }

    impl Wake for Cancel {
        fn wake(self: std::sync::Arc<Self>) {
            self.woken.store(true, Ordering::SeqCst);
            if let Some(pool) = self.pool.upgrade() {
                pool.cancel(self.id);
            }
        }
    }

    /// The threads and the queue of one runtime's blocking jobs. Clones share it.
    #[derive(Clone)]
    pub struct BlockingPool {
        inner: Arc<Inner>,
    }

    impl BlockingPool {
        /// A pool that gets its threads from `start`, which must run the work it is given on a thread that may block,
        /// or return the error and never run it, or run it later: a pool told of a failure ignores that work.
        /// A backend whose threads are kept idle for it sets `idle_timeout` to zero.
        pub fn new(
            limits: BlockingLimits,
            start: impl Fn(Box<dyn FnOnce() + Send>) -> io::Result<()> + Send + Sync + 'static,
        ) -> Self {
            Self {
                inner: Arc::new(Inner {
                    state: Mutex::new(State::default()),
                    work: Condvar::new(),
                    done: Condvar::new(),
                    start_known: Condvar::new(),
                    next: AtomicU64::new(0),
                    grace: Mutex::new(limits.shutdown_grace),
                    limits,
                    start: Box::new(start),
                }),
            }
        }

        pub(crate) fn submit(&self, mut job: Job) -> Result<(), SpawnBlockingError> {
            let inner = &self.inner;
            let id = inner.next.fetch_add(1, Ordering::Relaxed);
            let cancel = std::sync::Arc::new(Cancel {
                pool: Arc::downgrade(inner),
                id,
                woken: AtomicBool::new(false),
            });
            // A job whose scope is cancelled already ends here.
            if job.poll(&Waker::from(std::sync::Arc::clone(&cancel))) {
                return Ok(());
            }
            let max = inner
                .limits
                .max_threads
                .saturating_add(inner.limits.max_waiting_jobs);
            let mut state = inner.lock();
            // Cancelled jobs are destroyed by the pool's threads. Where those do not keep up, or none can be had, the
            // caller destroys them, so that what is kept of them stays within the limits.
            if state.cancelled.len() >= max {
                let cancelled = std::mem::take(&mut state.cancelled);
                drop(state);
                drop(cancelled);
                state = inner.lock();
            }
            loop {
                // Seen under the lock: a cancellation that comes later finds the job in the queue.
                if state.closed || cancel.woken.load(Ordering::SeqCst) {
                    drop(state);
                    return Ok(());
                }
                if state.waiting.len() + state.running >= max {
                    drop(state);
                    return Err(SpawnBlockingError::Full { max });
                }
                let all = state.threads >= inner.limits.max_threads;
                // A thread that has started takes every waiting job before it ends.
                if state.started > 0 && (all || state.waiting.len() < state.idle) {
                    state.waiting.insert(id, job);
                    inner.work.notify_one();
                    return Ok(());
                }
                if !all {
                    break;
                }
                // Every thread is still being started, and any of them may fail.
                state = inner
                    .start_known
                    .wait(state)
                    .unwrap_or_else(PoisonError::into_inner);
            }
            state.waiting.insert(id, job);
            state.threads += 1;
            drop(state);
            let Err(error) = self.start_runner() else {
                return Ok(());
            };
            let mut state = inner.lock();
            state.threads -= 1;
            inner.start_known.notify_all();
            // With a started thread the job is run by it; with none it is withdrawn and refused.
            if state.started == 0
                && let Some(refused) = state.waiting.remove(&id)
            {
                drop(state);
                drop(refused);
                return Err(SpawnBlockingError::NoThread(error));
            }
            Ok(())
        }

        /// Starts a thread that runs jobs, which the caller has counted in `threads`.
        fn start_runner(&self) -> io::Result<()> {
            let counted = std::sync::Arc::new(AtomicBool::new(false));
            let in_thread = std::sync::Arc::clone(&counted);
            self.start_thread(move |inner| inner.run(&in_thread))?;
            // The thread may have run already, and even ended.
            self.inner.count_started(&mut self.inner.lock(), &counted);
            Ok(())
        }

        /// Starts a thread on `body`. After an error `body` never runs, whatever `start` does with the work.
        fn start_thread(&self, body: impl FnOnce(&Arc<Inner>) + Send + 'static) -> io::Result<()> {
            let claimed = std::sync::Arc::new(AtomicBool::new(false));
            let (inner, claim) = (Arc::clone(&self.inner), std::sync::Arc::clone(&claimed));
            let started = (self.inner.start)(Box::new(move || {
                if !claim.swap(true, Ordering::SeqCst) {
                    body(&inner);
                }
            }));
            // Work that has run already was started, whatever was reported.
            if started.is_err() && !claimed.swap(true, Ordering::SeqCst) {
                return started;
            }
            Ok(())
        }

        /// Refuses new jobs, which report `Cancelled`, and discards those waiting. Running jobs go on.
        pub fn close(&self) {
            let mut state = self.inner.lock();
            state.closed = true;
            self.inner.start_known.notify_all();
            let waiting = std::mem::take(&mut state.waiting);
            let cancelled = std::mem::take(&mut state.cancelled);
            self.inner.work.notify_all();
            drop(state);
            drop((waiting, cancelled));
        }

        /// Waits up to the shutdown grace for the running jobs to end, and says whether none is left. Called from one
        /// of the pool's own jobs it does not wait, so that no thread waits for itself. A wait that ran out is not
        /// repeated: a later call answers at once.
        pub fn wait(&self) -> bool {
            let grace = self.shutdown_grace();
            let state = self.inner.lock();
            if state.running == 0 || self.on_own_thread() {
                return state.running == 0;
            }
            #[cfg(not(loom))]
            let state = self
                .inner
                .done
                .wait_timeout_while(state, grace, |state| state.running > 0)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
            // Loom has no clock: a model waits for the jobs.
            #[cfg(loom)]
            let state = {
                let _ = grace;
                let mut state = state;
                while state.running > 0 {
                    state = self.inner.done.wait(state).unwrap();
                }
                state
            };
            let ended = state.running == 0;
            drop(state);
            if !ended {
                self.set_shutdown_grace(Duration::ZERO);
            }
            ended
        }

        /// Whether a job is running.
        pub fn is_busy(&self) -> bool {
            self.inner.lock().running > 0
        }

        /// How long shutting down waits for the running jobs.
        pub fn shutdown_grace(&self) -> Duration {
            *self
                .inner
                .grace
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
        }

        /// Replaces the shutdown grace, for one shutdown that is to wait longer or shorter.
        pub fn set_shutdown_grace(&self, grace: Duration) {
            *self
                .inner
                .grace
                .lock()
                .unwrap_or_else(PoisonError::into_inner) = grace;
        }

        /// Whether the calling thread is running one of this pool's jobs.
        pub fn on_own_thread(&self) -> bool {
            RUNNING_FOR.get() == Arc::as_ptr(&self.inner) as usize
        }
    }

    impl Inner {
        fn lock(&self) -> MutexGuard<'_, State> {
            self.state.lock().unwrap_or_else(PoisonError::into_inner)
        }

        /// Counts a thread as started, once: by the thread itself or by whoever started it, whichever is first.
        fn count_started(&self, state: &mut State, counted: &AtomicBool) {
            if !counted.swap(true, Ordering::SeqCst) {
                state.started += 1;
                self.start_known.notify_all();
            }
        }

        /// Takes a waiting job out of the queue, freeing its place. It is destroyed by a thread of the pool and not
        /// here: this is called from inside a wake-up, where a destructor may need a lock that is held.
        fn cancel(self: &Arc<Self>, id: u64) {
            let mut state = self.lock();
            let Some(job) = state.waiting.remove(&id) else {
                return;
            };
            state.cancelled.push(job);
            if state.idle > 0 {
                self.work.notify_one();
                return;
            }
            if state.cleaning {
                return;
            }
            state.cleaning = true;
            drop(state);
            let pool = BlockingPool {
                inner: Arc::clone(self),
            };
            // With no thread to be had, the next one to look destroys it.
            if pool.start_thread(Inner::clean).is_err() {
                self.lock().cleaning = false;
            }
        }

        /// Destroys cancelled jobs until none is left.
        fn clean(self: &Arc<Self>) {
            let outer = RUNNING_FOR.replace(Arc::as_ptr(self) as usize);
            loop {
                let mut state = self.lock();
                let Some(job) = state.cancelled.pop() else {
                    state.cleaning = false;
                    break;
                };
                drop(state);
                drop(job);
            }
            RUNNING_FOR.set(outer);
        }

        /// Runs jobs until there is none and the thread has been idle long enough.
        fn run(self: &Arc<Self>, counted: &AtomicBool) {
            let outer = RUNNING_FOR.replace(Arc::as_ptr(self) as usize);
            let mut state = self.lock();
            self.count_started(&mut state, counted);
            loop {
                if let Some(job) = state.cancelled.pop() {
                    drop(state);
                    drop(job);
                    state = self.lock();
                    continue;
                }
                if let Some((_, mut job)) = state.waiting.pop_first() {
                    state.running += 1;
                    drop(state);
                    // The job alone keeps its grant from here, and so its place goes when its future does.
                    if let Some(granted) = job.granted.take() {
                        *granted.lock().unwrap_or_else(PoisonError::into_inner) =
                            Some(Place(Arc::clone(self)));
                    }
                    let ended = job.poll(Waker::noop());
                    debug_assert!(ended, "a granted job completes on its first poll");
                    drop(job);
                    state = self.lock();
                    continue;
                }
                if state.closed || self.limits.idle_timeout.is_zero() {
                    break;
                }
                state.idle += 1;
                let (woken, timeout) = self
                    .work
                    .wait_timeout(state, self.limits.idle_timeout)
                    .unwrap_or_else(PoisonError::into_inner);
                state = woken;
                state.idle -= 1;
                if timeout.timed_out() && state.waiting.is_empty() && state.cancelled.is_empty() {
                    break;
                }
            }
            state.threads -= 1;
            state.started -= 1;
            drop(state);
            RUNNING_FOR.set(outer);
        }
    }
}
