//! A work-sharing executor on `async-task`, written in safe Rust.
//!
//! Tasks are queued on one shared queue and run by any worker that calls [`Executor::run`], or by a caller of
//! [`Executor::try_tick`]. Every task is listed in a registry while it lives, so that [`Executor::shutdown`] can reach
//! the ones that are waiting and drop their futures. The registry is split into one shard for each worker: a task is
//! listed in the shard of the worker that first polls it and removed from the same shard when its future is dropped,
//! so a worker that runs its tasks to the end never contends with another over the registry.
//!
//! An executor made with [`Executor::with_local_queues`] also gives each worker a queue of its own. A task that a
//! worker spawns or wakes goes to that worker's queue, where the worker takes it next and an idle worker may steal it;
//! tasks from other threads go to the shared queue. The shared queue is looked at first every so often, so that it is not
//! starved.
//!
//! # Lifecycle
//!
//! - A task that was spawned but never polled sits in the queue. Shutdown closes the queue and drops what it holds.
//! - A task that is waiting holds its waker in a shard. Shutdown closes every shard, takes the wakers out and wakes
//!   them; a woken task on a closed queue is dropped, and so is its future. A shard refuses an entry once it is closed,
//!   so a task that first polls during shutdown is dropped by its own poll and cannot be missed.
//! - A task whose waker is held somewhere else (a timer, a channel) is dropped the same way. When that waker is woken
//!   or dropped later, the task's memory is freed and nothing runs.
//! - A detached task is a task like any other. A task that is cancelled is dropped by the next worker to take it, and
//!   leaves its shard when its future drops.
//! - The executor is not leaked. Its state is shared by the tasks and workers that hold it and is freed with the last
//!   of them. Shutdown breaks the cycle between the state, the registry and the tasks' schedule functions.

use std::cell::{Cell, RefCell};
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll, Waker};

use async_task::{Builder, Runnable, Task};
use concurrent_queue::{ConcurrentQueue, PopError, PushError};

/// How many tasks a worker runs before it returns to its driver, so that a driver that also polls I/O does so.
const TASKS_PER_TURN: usize = 200;

/// How often a worker looks at the shared queue before its own, so that tasks queued from outside are not starved.
const SHARED_QUEUE_INTERVAL: u32 = 61;

static NEXT_EXECUTOR: AtomicUsize = AtomicUsize::new(1);

/// When a task queued on a worker's own queue wakes a sleeping worker to steal.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LocalWake {
    /// When the queue holds a second task, which the worker that owns it will not take next.
    Surplus,
    /// On every task, so that an idle worker can take it while the owner runs a long one.
    Every,
}

/// The wakers of the tasks listed in one shard, and whether the shard still takes entries.
#[derive(Default)]
struct Entries {
    wakers: Vec<Option<Waker>>,
    free: Vec<usize>,
    closed: bool,
}

impl Entries {
    fn insert(&mut self, waker: &Waker) -> Option<usize> {
        if self.closed {
            return None;
        }
        let waker = Some(waker.clone());
        Some(if let Some(index) = self.free.pop() {
            self.wakers[index] = waker;
            index
        } else {
            self.wakers.push(waker);
            self.wakers.len() - 1
        })
    }

    fn remove(&mut self, index: usize) {
        self.wakers[index] = None;
        self.free.push(index);
    }

    fn live(&self) -> usize {
        self.wakers.len() - self.free.len()
    }
}

type Shard = Mutex<Entries>;

/// The workers that have nothing to run, each waiting to be woken by a task being queued.
#[derive(Default)]
struct Sleepers {
    /// How many workers sleep, woken or not.
    count: usize,
    /// The workers that sleep and have not been woken, by id. A sleeping worker that is not here has been woken.
    wakers: Vec<(usize, Waker)>,
    free_ids: Vec<usize>,
}

impl Sleepers {
    fn insert(&mut self, waker: &Waker) -> usize {
        let id = self.free_ids.pop().unwrap_or(self.count + 1);
        self.count += 1;
        self.wakers.push((id, waker.clone()));
        id
    }

    /// Records a new waker for a worker that sleeps. False if it was woken meanwhile, so it must look for work.
    fn update(&mut self, id: usize, waker: &Waker) -> bool {
        if let Some(entry) = self.wakers.iter_mut().find(|entry| entry.0 == id) {
            entry.1.clone_from(waker);
            return true;
        }
        self.wakers.push((id, waker.clone()));
        false
    }

    /// Removes a worker. True if it had been woken.
    fn remove(&mut self, id: usize) -> bool {
        self.count -= 1;
        self.free_ids.push(id);
        match self.wakers.iter().rposition(|entry| entry.0 == id) {
            Some(at) => {
                self.wakers.remove(at);
                false
            }
            None => true,
        }
    }

    /// True if no worker sleeps or one has been woken and not yet looked for work.
    fn is_woken(&self) -> bool {
        self.count == 0 || self.count > self.wakers.len()
    }

    /// Takes the waker of one sleeping worker, unless one has been woken and has not yet resumed.
    fn wake_one(&mut self) -> Option<Waker> {
        if self.wakers.len() == self.count {
            self.wakers.pop().map(|entry| entry.1)
        } else {
            None
        }
    }
}

fn lock(shard: &Shard) -> MutexGuard<'_, Entries> {
    shard.lock().unwrap_or_else(PoisonError::into_inner)
}

struct Core {
    id: usize,
    local_wake: LocalWake,
    queue: ConcurrentQueue<Runnable>,
    /// One queue for each worker, or none when every task goes through the shared queue.
    locals: Vec<ConcurrentQueue<Runnable>>,
    sleepers: Mutex<Sleepers>,
    /// True while a worker has been woken and has not yet looked for work, or no worker sleeps: a queued task then
    /// needs no wake-up and no lock is taken.
    woken: AtomicBool,
    shards: Vec<Arc<Shard>>,
    next_home: AtomicUsize,
}

impl Core {
    /// The next worker slot in turn: its index and its registry shard.
    fn home(&self) -> (usize, Arc<Shard>) {
        let at = self.next_home.fetch_add(1, Ordering::Relaxed) % self.shards.len();
        (at, Arc::clone(&self.shards[at]))
    }

    /// Queues a task: on the queue of the worker that is running, if there is one and it has a queue, otherwise on the
    /// shared queue. A task that cannot be queued because the executor has shut down is dropped.
    fn push(&self, runnable: Runnable) {
        let local = match WORKER.get() {
            Some((id, index)) if id == self.id && index < self.locals.len() => Some(index),
            _ => None,
        };
        match local {
            Some(index) => match self.locals[index].push(runnable) {
                Ok(()) => {
                    if self.local_wake == LocalWake::Every || self.locals[index].len() > 1 {
                        self.wake_a_worker();
                    }
                }
                Err(PushError::Closed(runnable) | PushError::Full(runnable)) => drop(runnable),
            },
            None => match self.queue.push(runnable) {
                Ok(()) => self.wake_a_worker(),
                Err(PushError::Closed(runnable) | PushError::Full(runnable)) => drop(runnable),
            },
        }
    }

    /// The next task for worker `index` (or for a caller of a tick, with `None`), looking at the worker's own queue,
    /// then the shared queue, then the queues of the other workers.
    fn find(&self, index: Option<usize>, tick: u32) -> Found {
        let mut closed = true;
        let mut take = |queue: &ConcurrentQueue<Runnable>| match queue.pop() {
            Ok(runnable) => Some(runnable),
            Err(PopError::Empty) => {
                closed = false;
                None
            }
            Err(PopError::Closed) => None,
        };
        let own = index.filter(|index| *index < self.locals.len());
        let found = if own.is_some() && tick.is_multiple_of(SHARED_QUEUE_INTERVAL) {
            take(&self.queue).or_else(|| take(&self.locals[own.unwrap_or(0)]))
        } else {
            own.and_then(|own| take(&self.locals[own]))
                .or_else(|| take(&self.queue))
        };
        let found = found.or_else(|| {
            let start = own.map_or(0, |own| own + 1);
            (0..self.locals.len())
                .map(|offset| (start + offset) % self.locals.len())
                .filter(|victim| Some(*victim) != own)
                .find_map(|victim| take(&self.locals[victim]))
        });
        match found {
            Some(runnable) => Found::Task(runnable),
            None if closed => Found::Closed,
            None => Found::Empty,
        }
    }

    fn lock_sleepers(&self) -> MutexGuard<'_, Sleepers> {
        self.sleepers.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Wakes one sleeping worker to take a task that was queued, if none has been woken already.
    fn wake_a_worker(&self) {
        if self
            .woken
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
        {
            let waker = self.lock_sleepers().wake_one();
            if let Some(waker) = waker {
                waker.wake();
            }
        }
    }

    fn shutdown(&self) {
        self.queue.close();
        for local in &self.locals {
            local.close();
        }
        let sleeping: Vec<Waker> = self
            .lock_sleepers()
            .wakers
            .drain(..)
            .map(|entry| entry.1)
            .collect();
        for waker in sleeping {
            waker.wake();
        }
        for shard in &self.shards {
            let waiting: Vec<Waker> = {
                let mut entries = lock(shard);
                entries.closed = true;
                entries.wakers.iter_mut().filter_map(Option::take).collect()
            };
            // No lock is held: a woken task is dropped here, and dropping it takes its shard's lock to leave the list.
            for waker in waiting {
                waker.wake();
            }
        }
        while let Ok(runnable) = self.queue.pop() {
            drop(runnable);
        }
        for local in &self.locals {
            while let Ok(runnable) = local.pop() {
                drop(runnable);
            }
        }
    }
}

enum Found {
    Task(Runnable),
    Empty,
    Closed,
}

thread_local! {
    /// The executor and worker index of the worker running on this thread, while it runs tasks.
    static WORKER: Cell<Option<(usize, usize)>> = const { Cell::new(None) };
    /// The shard that tasks first polled on this thread are listed in, set while a worker or a tick runs tasks.
    static HOME: RefCell<Option<Arc<Shard>>> = const { RefCell::new(None) };
}

/// Makes `home` the shard of the current thread, and the thread worker `index` of executor `id`, until dropped.
struct HomeGuard {
    shard: Option<Arc<Shard>>,
    worker: Option<(usize, usize)>,
}

impl HomeGuard {
    fn enter(id: usize, index: usize, home: &Arc<Shard>) -> Self {
        Self {
            shard: HOME.with(|slot| slot.replace(Some(Arc::clone(home)))),
            worker: WORKER.replace(Some((id, index))),
        }
    }
}

impl Drop for HomeGuard {
    fn drop(&mut self) {
        HOME.with(|slot| *slot.borrow_mut() = self.shard.take());
        WORKER.set(self.worker);
    }
}

pin_project_lite::pin_project! {
    /// A task body that lists its waker in a shard from its first poll until it is dropped.
    struct Registered<F> {
        #[pin]
        inner: F,
        entry: Option<(Arc<Shard>, usize)>,
    }

    impl<F> PinnedDrop for Registered<F> {
        fn drop(this: Pin<&mut Self>) {
            if let Some((shard, index)) = this.project().entry.take() {
                lock(&shard).remove(index);
            }
        }
    }
}

impl<F: Future> Future for Registered<F> {
    type Output = F::Output;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<F::Output> {
        let this = self.project();
        if this.entry.is_none() {
            let shard = HOME
                .with(|slot| slot.borrow().clone())
                .expect("a task is polled by a worker or a tick, which set the shard");
            let index = lock(&shard).insert(cx.waker());
            match index {
                Some(index) => *this.entry = Some((shard, index)),
                None => {
                    // The executor has shut down: waking the task on its closed queue drops it.
                    cx.waker().wake_by_ref();
                    return Poll::Pending;
                }
            }
        }
        this.inner.poll(cx)
    }
}

/// The executor. Dropping it shuts it down.
pub struct Executor {
    core: Arc<Core>,
}

impl Executor {
    /// An executor whose registry has `shards` shards; one for each worker is the intended count.
    ///
    /// # Panics
    ///
    /// If `shards` is zero.
    #[must_use]
    pub fn new(shards: usize) -> Self {
        Self::build(shards, None)
    }

    /// An executor with `workers` registry shards and a queue for each worker; see the crate documentation.
    ///
    /// # Panics
    ///
    /// If `workers` is zero.
    #[must_use]
    pub fn with_local_queues(workers: usize, wake: LocalWake) -> Self {
        Self::build(workers, Some(wake))
    }

    fn build(shards: usize, local_wake: Option<LocalWake>) -> Self {
        assert!(shards > 0, "an executor has at least one registry shard");
        Self {
            core: Arc::new(Core {
                id: NEXT_EXECUTOR.fetch_add(1, Ordering::Relaxed),
                queue: ConcurrentQueue::unbounded(),
                local_wake: local_wake.unwrap_or(LocalWake::Surplus),
                locals: if local_wake.is_some() {
                    (0..shards).map(|_| ConcurrentQueue::unbounded()).collect()
                } else {
                    Vec::new()
                },
                sleepers: Mutex::new(Sleepers::default()),
                woken: AtomicBool::new(false),
                shards: (0..shards).map(|_| Arc::new(Shard::default())).collect(),
                next_home: AtomicUsize::new(0),
            }),
        }
    }

    /// Spawns a task. After shutdown the task is dropped at once and its handle reports it cancelled.
    pub fn spawn<T: Send + 'static>(
        &self,
        future: impl Future<Output = T> + Send + 'static,
    ) -> Task<T> {
        let core = Arc::clone(&self.core);
        let schedule = move |runnable: Runnable| core.push(runnable);
        let (runnable, task) = Builder::new().propagate_panic(true).spawn(
            |()| Registered {
                inner: future,
                entry: None,
            },
            schedule,
        );
        runnable.schedule();
        task
    }

    /// Runs one queued task, if there is one, on the current thread.
    pub fn try_tick(&self) -> bool {
        let (index, home) = self.core.home();
        let _home = HomeGuard::enter(self.core.id, index, &home);
        match self.core.find(None, 1) {
            Found::Task(runnable) => {
                runnable.run();
                true
            }
            Found::Empty | Found::Closed => false,
        }
    }

    /// A future that runs tasks until the executor shuts down. Each worker drives one, for example with
    /// `async_io::block_on`, which also lets the worker wait in the I/O reactor while it has nothing to run.
    #[must_use]
    pub fn run(&self) -> Run {
        let (index, home) = self.core.home();
        Run {
            core: Arc::clone(&self.core),
            index,
            home,
            ticks: 0,
            sleeping: 0,
        }
    }

    /// Closes the queue and the registry and drops every task that has not finished. Safe to call again and from
    /// inside a task.
    pub fn shutdown(&self) {
        self.core.shutdown();
    }

    /// Whether [`Executor::shutdown`] has run.
    #[must_use]
    pub fn is_shut_down(&self) -> bool {
        self.core.queue.is_closed()
    }

    /// How many tasks are listed in the registry: the ones that have been polled and not yet dropped.
    #[must_use]
    pub fn registered(&self) -> usize {
        self.core
            .shards
            .iter()
            .map(|shard| lock(shard).live())
            .sum()
    }

    /// How many handles to the executor's state exist: the executor, its workers, and the schedule function of every
    /// task that is not yet dropped. A test of reclamation watches this reach one and then zero.
    #[must_use]
    pub fn state_handles(&self) -> usize {
        Arc::strong_count(&self.core)
    }

    /// A weak reference to the executor's state, to check that it is freed.
    #[must_use]
    pub fn watch(&self) -> std::sync::Weak<impl Send + Sync + 'static> {
        Arc::downgrade(&self.core)
    }
}

impl Drop for Executor {
    fn drop(&mut self) {
        self.core.shutdown();
    }
}

/// The future that [`Executor::run`] returns.
pub struct Run {
    core: Arc<Core>,
    index: usize,
    home: Arc<Shard>,
    ticks: u32,
    /// This worker's id among the sleepers, or zero while it is awake.
    sleeping: usize,
}

impl Run {
    /// Records that this worker has nothing to run. False if it was woken since, so it must look for work again.
    fn sleep(&mut self, waker: &Waker) -> bool {
        let mut sleepers = self.core.lock_sleepers();
        let moved = if self.sleeping == 0 {
            self.sleeping = sleepers.insert(waker);
            true
        } else {
            !sleepers.update(self.sleeping, waker)
        };
        self.core
            .woken
            .store(sleepers.is_woken(), Ordering::Release);
        moved
    }

    fn wake_up(&mut self) {
        if self.sleeping != 0 {
            let mut sleepers = self.core.lock_sleepers();
            sleepers.remove(self.sleeping);
            self.core
                .woken
                .store(sleepers.is_woken(), Ordering::Release);
        }
        self.sleeping = 0;
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        if self.sleeping != 0 {
            let mut sleepers = self.core.lock_sleepers();
            let was_woken = sleepers.remove(self.sleeping);
            self.core
                .woken
                .store(sleepers.is_woken(), Ordering::Release);
            drop(sleepers);
            // A worker that was woken for a task and goes away hands the wake-up to another.
            if was_woken {
                self.core.wake_a_worker();
            }
        }
    }
}

impl Future for Run {
    type Output = ();

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        let this = self.get_mut();
        let _home = HomeGuard::enter(this.core.id, this.index, &this.home);
        let mut ran = 0;
        loop {
            this.ticks = this.ticks.wrapping_add(1);
            match this.core.find(Some(this.index), this.ticks) {
                Found::Task(runnable) => {
                    this.wake_up();
                    // Another worker takes over the queue while this one runs a task that may be long.
                    this.core.wake_a_worker();
                    runnable.run();
                    ran += 1;
                    if ran == TASKS_PER_TURN {
                        cx.waker().wake_by_ref();
                        return Poll::Pending;
                    }
                }
                Found::Closed => {
                    this.wake_up();
                    return Poll::Ready(());
                }
                Found::Empty => {
                    // Sleep, then look at the queues again, so that a task queued in between is not missed.
                    if !this.sleep(cx.waker()) {
                        return Poll::Pending;
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::future::pending;
    use std::sync::atomic::AtomicBool;

    use super::*;

    struct Flag(Arc<AtomicBool>);

    impl Drop for Flag {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }

    /// A task taken from the queue before shutdown and first polled after it is refused a place in the registry, and
    /// is dropped by its own poll instead of waiting for ever.
    #[test]
    fn a_task_polled_for_the_first_time_after_shutdown_is_dropped() {
        let executor = Executor::new(2);
        let dropped = Arc::new(AtomicBool::new(false));
        let flag = Flag(Arc::clone(&dropped));
        executor
            .spawn(async move {
                let _flag = flag;
                pending::<()>().await;
            })
            .detach();
        let runnable = executor.core.queue.pop().expect("the task is queued");
        executor.shutdown();
        let (index, home) = executor.core.home();
        let _home = HomeGuard::enter(executor.core.id, index, &home);
        runnable.run();
        assert!(dropped.load(Ordering::SeqCst));
        assert_eq!(executor.registered(), 0);
    }
}
