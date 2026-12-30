//! An executor on `async-task`, written in safe Rust, with a choice of scheduling policies.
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
//! Three further policies exist to be measured against these. With a queued hand-off, a worker that takes a task wakes
//! another only if it had been sleeping and a task still waits. With owned queues, a task belongs to one worker, which
//! alone runs it: the one named by [`placed_on`], else the worker that spawns it, else the next in turn (a caller of
//! [`Executor::try_tick`] is no worker and takes from any queue). Lending queues are owned queues in which an idle worker
//! runs a task of a worker that has at least two waiting; the task goes back to its owner the next time it is woken.
//! Under both owned policies a task waits for its owner however busy that is, unless it is lent, so they suit work that
//! does not hold a worker for long.
//!
//! # Lifecycle
//!
//! - A task that was spawned but never polled sits in the queue. Shutdown closes the queue and drops what it holds.
//! - A task that is waiting holds its waker in a shard. Shutdown closes every shard, takes the wakers out and wakes
//!   them; a woken task on a closed queue is dropped, and so is its future. A shard refuses an entry once it is closed,
//!   so a task that first polls during shutdown is dropped by its own poll and cannot be missed.
//! - A task whose waker is held somewhere else (a timer, a channel) is dropped the same way. When that waker is woken
//!   or dropped later, the task's memory is freed and nothing runs.
//! - A task taken from a queue after shutdown began is dropped and not run.
//! - A wake or a spawn that races the closing of the queues may be running under a lock of its caller, so its task is
//!   destroyed by a thread started for that, not inside the call.
//! - A detached task is a task like any other. A task that is cancelled is dropped by the next worker to take it, and
//!   leaves its shard when its future drops.
//! - The executor is not leaked. Its state is shared by the tasks and workers that hold it and is freed with the last
//!   of them. Shutdown breaks the cycle between the state, the registry and the tasks' schedule functions.

#![forbid(unsafe_code)]

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::future::Future;
use std::marker::PhantomData;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::task::{Context, Poll, Waker};
use std::time::{Duration, Instant};

use async_task::{Builder, Runnable, Schedule, ScheduleInfo, Task, WithInfo};

use counts::{Counts, Event};
use idle::Idle;
use sync::{AtomicBool, Count, Mutex, fence, lock};
use turn::{Budget, Pace};
use watch::{Look, Watch, Watcher};

mod cleanup;
mod counts;
mod idle;
#[cfg(all(test, loom))]
mod model;
mod sync;
mod turn;
mod watch;
use concurrent_queue::{ConcurrentQueue, ForcePushError, PopError, PushError};

/// The most tasks one steal takes from a queue when half of it is stolen.
const STOLEN_AT_MOST: usize = 32;

/// How often a worker looks at the shared queue before its own, so that tasks queued from outside are not starved.
const SHARED_QUEUE_INTERVAL: u32 = 61;

/// How often a worker looks at its queue before its slot, so that a task parked in the slot does not hold up the queue.
const SLOT_INTERVAL: u32 = 4;

/// How many tasks must wait for a worker before another worker may run one of them, when queues lend.
const LENDABLE: usize = 2;

static NEXT_EXECUTOR: AtomicUsize = AtomicUsize::new(1);

/// Who may run a queued task, and when a worker that takes one wakes another.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Policy {
    /// Any worker may run any task, and a worker that takes one wakes another to look after the rest.
    Free,
    /// Any worker may run any task. Only a worker that had slept wakes another, and only while a task still waits.
    QueuedHandoff,
    /// A task is queued for the worker that owns it, which alone runs it.
    Owned,
    /// As [`Policy::Owned`], but an idle worker may run a task of a worker that has [`LENDABLE`] waiting.
    Lending,
    /// A lone task waits for the worker that queued it while another worker watches; an idle worker may run a task of a
    /// worker that has [`LENDABLE`] waiting, and the watcher one of a worker that is held.
    Watched,
    /// As `Free`, but a worker is asked for only when work would otherwise wait.
    Selective,
}

/// The wakers of the tasks listed in one shard.
#[derive(Default)]
struct Entries {
    wakers: Vec<Option<Waker>>,
    free: Vec<usize>,
}

/// One part of the registry: the wakers of the tasks that polled on a worker, and whether shutdown has begun.
#[derive(Default)]
struct Shard {
    entries: Mutex<Entries>,
    /// Set before shutdown wakes the listed tasks; a shard that is closing takes no entries.
    closing: AtomicBool,
}

impl Shard {
    fn insert(&self, waker: &Waker) -> Option<usize> {
        let mut entries = lock(&self.entries);
        if self.closing.load(Ordering::Acquire) {
            return None;
        }
        let waker = Some(waker.clone());
        Some(if let Some(index) = entries.free.pop() {
            entries.wakers[index] = waker;
            index
        } else {
            entries.wakers.push(waker);
            entries.wakers.len() - 1
        })
    }

    fn remove(&self, index: usize) {
        let mut entries = lock(&self.entries);
        entries.wakers[index] = None;
        entries.free.push(index);
    }

    fn live(&self) -> usize {
        let entries = lock(&self.entries);
        entries.wakers.len() - entries.free.len()
    }
}

/// Who may take the task in a worker's next-task slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NextTask {
    /// Any idle worker, as it may take a queued task.
    Shared,
    /// Only the worker whose slot it is. No worker is woken for it, so it waits as long as the poll that is running,
    /// however many workers sleep.
    Private,
}

impl NextTask {
    /// The name settings use.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Shared => "shared",
            Self::Private => "private",
        }
    }

    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        [Self::Shared, Self::Private]
            .into_iter()
            .find(|slot| slot.name() == name)
    }
}

/// Who can take what was just queued for a worker.
enum Reach {
    AnyWorker,
    /// It went into an empty private slot.
    ItsWorker,
}

/// A worker's tasks that yielded, where those woken from elsewhere run ahead of them.
struct Yielded {
    queue: ConcurrentQueue<Runnable>,
    /// How many other tasks the worker has taken while one waited here.
    passed_over: AtomicUsize,
}

struct Core {
    id: usize,
    policy: Policy,
    queue: ConcurrentQueue<Runnable>,
    /// One queue for each worker, or none when every task goes through the shared queue.
    locals: Vec<ConcurrentQueue<Runnable>>,
    /// One slot for each worker, or none: the task a running task spawned or woke while the slot was empty, which the
    /// worker runs before its queue and any worker may take.
    slots: Vec<ConcurrentQueue<Runnable>>,
    /// Whether only its own worker takes from a slot.
    private_slots: bool,
    /// Whether a task for a full slot takes it, and the one that was there goes on the queue.
    newest_in_slot: bool,
    /// One for each worker, or none: with them, the oldest task that yielded waits until the worker's queue and slot are
    /// empty, or until `yielded_waits` tasks have gone ahead of it.
    yielded: Vec<Yielded>,
    yielded_waits: usize,
    /// Whether a worker that steals from a queue takes up to half of it, where it otherwise takes one task.
    steals_half: bool,
    idle: Idle,
    /// How long a worker's turn is.
    budget: Budget,
    /// A task woken while it ran lets one task of the shared queue onto its worker's queue ahead of it.
    yields_admit_shared: bool,
    /// The watch over the workers' queues, under [`Policy::Watched`].
    watch: Option<Watch>,
    shards: Vec<Arc<Shard>>,
    next_home: AtomicUsize,
    /// The index the next worker takes: each call of [`Executor::run`] takes one in turn, so that every owned queue has a
    /// worker.
    next_runner: AtomicUsize,
    /// What destroys a task that is discarded, where the default is to drop it.
    discard: OnceLock<Box<dyn Fn(Runnable) + Send + Sync>>,
    counts: Counts,
    /// Set when shutdown begins: from then on no task is run.
    stopping: AtomicBool,
    /// The executor whose waiting tasks this one's idle workers take, and how many may run them at once.
    /// Neither link keeps an executor alive, so no arrangement of lending can.
    source: OnceLock<(std::sync::Weak<Core>, usize)>,
    /// How many of this executor's workers are running a task of `source`.
    lent: Count,
    /// The executor whose workers take this one's waiting tasks.
    borrower: OnceLock<std::sync::Weak<Core>>,
    /// How many of this executor's workers are running a task, counted only when there is a `borrower`.
    running: Count,
}

impl Core {
    /// Destroys a task that is not going to run, which drops its future. This is for a task found outside shutdown: one
    /// taken once shutdown began and one spawned after it, destroyed by the thread that found that, which need not be a
    /// worker; and one whose wake-up raced the closing of the queues, destroyed by [`cleanup`].
    ///
    /// A future's destructor can bring another such task here from inside this call. It waits for the call already
    /// destroying, so that a chain of tasks takes no stack.
    fn discard(&self, runnable: Runnable) {
        let Some(runnable) = Destroying::defer(self.id, runnable) else {
            return;
        };
        let destroying = Destroying::enter(self.id);
        self.destroy(runnable);
        if let Some(destroying) = destroying {
            while let Some(runnable) = destroying.next() {
                self.destroy(runnable);
            }
        }
    }

    /// Takes a task whose schedule function found the queues closed. A task woken while it ran (`yielded`) is scheduled
    /// by the thread that ran it, with no waker's lock held, and is destroyed there. Any other call may be inside a wake,
    /// so the task goes to [`cleanup`], unless this thread is destroying this executor's tasks and takes it in turn.
    fn unqueued(self: &Arc<Self>, runnable: Runnable, yielded: bool) {
        if yielded {
            self.discard(runnable);
        } else if let Some(runnable) = Destroying::defer(self.id, runnable) {
            cleanup::leave(Arc::clone(self), runnable);
        }
    }

    fn destroy(&self, runnable: Runnable) {
        match self.discard.get() {
            Some(discard) => discard(runnable),
            None => drop(runnable),
        }
    }

    /// Wakes a worker of the borrower when every worker here is running a task, so that what waits can be taken.
    fn ask_borrower(&self) {
        let Some(borrower) = self.borrower.get().and_then(std::sync::Weak::upgrade) else {
            return;
        };
        if self.running.load(Ordering::SeqCst) >= self.shards.len()
            && let Some((_, most)) = borrower.source.get()
            && borrower.lent.load(Ordering::SeqCst) < *most
        {
            borrower.wake_a_worker();
        }
    }

    /// Whether `borrow` would find a task.
    fn can_borrow(&self) -> bool {
        self.source.get().is_some_and(|(source, most)| {
            source.upgrade().is_some_and(|source| {
                source.running.load(Ordering::SeqCst) >= source.shards.len()
                    && !source.queue.is_empty()
                    && self.lent.load(Ordering::SeqCst) < *most
            })
        })
    }

    /// A waiting task of `source` for a worker here to run: only when the source's own workers are all running one, and
    /// fewer than the bound here are.
    /// The task comes with the executor it was taken from.
    fn borrow(&self) -> Option<(Arc<Core>, Runnable)> {
        let (source, most) = self.source.get()?;
        let source = source.upgrade()?;
        loop {
            if source.running.load(Ordering::SeqCst) < source.shards.len()
                || source.queue.is_empty()
            {
                return None;
            }
            if self.lent.fetch_add(1, Ordering::SeqCst) >= *most {
                self.lent.fetch_sub(1, Ordering::SeqCst);
                return None;
            }
            if let Ok(runnable) = source.queue.pop() {
                return Some((source, runnable));
            }
            // What was queued while this held the place saw none free and woke nobody, so look again.
            self.lent.fetch_sub(1, Ordering::SeqCst);
        }
    }

    /// Runs a task taken by [`Core::borrow`], as a tick of the source would: it is listed there, and what it wakes goes
    /// to a shared queue.
    fn run_borrowed(&self, source: &Core, runnable: Runnable) {
        if source.is_stopping() {
            source.discard(runnable);
        } else {
            let home = source.a_shard();
            let _home = HomeGuard::enter_unbound(&home);
            runnable.run();
        }
        self.lent.fetch_sub(1, Ordering::SeqCst);
    }

    /// The next registry shard in turn.
    fn a_shard(&self) -> Arc<Shard> {
        let at = self.next_home.fetch_add(1, Ordering::Relaxed) % self.shards.len();
        Arc::clone(&self.shards[at])
    }

    /// The index of the worker running on this thread, if it is one of this executor's with a queue of its own.
    fn own_index(&self) -> Option<usize> {
        match WORKER.with(Cell::get) {
            Some((id, index)) if id == self.id && index < self.locals.len() => Some(index),
            _ => None,
        }
    }

    /// The worker a new task belongs to, when tasks belong to workers.
    fn owner_of_a_new_task(&self) -> Option<usize> {
        if !matches!(self.policy, Policy::Owned | Policy::Lending) {
            return None;
        }
        let workers = self.locals.len();
        let placed = PLACE.with(Cell::get).map(|worker| worker % workers);
        Some(
            placed
                .or_else(|| self.own_index())
                .unwrap_or_else(|| self.next_home.fetch_add(1, Ordering::Relaxed) % workers),
        )
    }

    /// Queues a task for the worker that owns it.
    fn push_owned(self: &Arc<Self>, owner: usize, runnable: Runnable, yielded: bool) {
        match self.locals[owner].push(runnable) {
            Ok(()) => {
                self.note(Event::QueuedLocally);
                // The owner looks at its queue before it sleeps, so what it queues itself needs no wake-up.
                if self.own_index() != Some(owner) || BETWEEN_POLLS.with(Cell::get) {
                    self.note(Event::AskedToWake);
                    self.idle.wake_worker(owner);
                }
                if self.policy == Policy::Lending && self.locals[owner].len() >= LENDABLE {
                    self.wake_a_worker();
                }
            }
            Err(PushError::Closed(runnable) | PushError::Full(runnable)) => {
                self.unqueued(runnable, yielded)
            }
        }
    }

    /// Queues a task: on the queue of the worker that is running, if there is one and it has a queue, otherwise on the
    /// shared queue. A task that cannot be queued because the executor has shut down is dropped.
    /// `yielded` says that the task was woken while it ran.
    fn push(self: &Arc<Self>, runnable: Runnable, yielded: bool) {
        // Inside `keeping_first` only the first of a worker's woken tasks takes the local path.
        let own = self.own_index().filter(|_| {
            yielded || KEPT.with(|kept| kept.replace(kept.get().map(|_| true))) != Some(true)
        });
        match own {
            Some(index) => match self.push_local_after_shared(index, runnable, yielded) {
                // A sleeping worker must be able to take the task while the owner runs a long poll. When no worker
                // sleeps this is one failed compare-and-swap.
                Ok(reach) => {
                    if BETWEEN_POLLS.with(Cell::get) {
                        // This worker is waiting outside its run loop, so it is told to look.
                        self.idle.wake_worker(index);
                        // It takes one task next and may be held by it, so another worker is asked for whatever waits
                        // beyond that one.
                        if self.waiting_for(index) > 1 {
                            self.wake_a_worker();
                        }
                    } else if matches!(reach, Reach::AnyWorker) && self.needs_a_wake(index, yielded)
                    {
                        self.wake_a_worker();
                    }
                }
                Err(PushError::Closed(runnable) | PushError::Full(runnable)) => {
                    self.unqueued(runnable, yielded)
                }
            },
            None => match self.queue.push(runnable) {
                Ok(()) => {
                    self.ask_borrower();
                    self.note(Event::QueuedShared);
                    self.wake_a_worker();
                }
                Err(PushError::Closed(runnable) | PushError::Full(runnable)) => {
                    self.unqueued(runnable, yielded)
                }
            },
        }
    }

    /// How many tasks worker `index` has in its slot and its queue.
    fn waiting_for(&self, index: usize) -> usize {
        self.locals[index].len()
            + self.slots.get(index).map_or(0, ConcurrentQueue::len)
            + self.yielded.get(index).map_or(0, |later| later.queue.len())
    }

    /// Every queue that holds tasks of one worker.
    fn worker_queues(&self) -> impl Iterator<Item = &ConcurrentQueue<Runnable>> {
        self.locals
            .iter()
            .chain(&self.slots)
            .chain(self.yielded.iter().map(|later| &later.queue))
    }

    /// Every queue of a worker's that another worker may take from.
    fn takeable_queues(&self) -> impl Iterator<Item = &ConcurrentQueue<Runnable>> {
        let slots: &[_] = if self.private_slots { &[] } else { &self.slots };
        self.locals
            .iter()
            .chain(slots)
            .chain(self.yielded.iter().map(|later| &later.queue))
    }

    /// Moves what waits in worker `index`'s private slot to its queue, where any worker may take it: its own is about
    /// to do something other than run tasks. Returns whether a task moved.
    fn give_up_slot(&self, index: usize) -> bool {
        if !self.private_slots {
            return false;
        }
        let Some(Ok(runnable)) = self.slots.get(index).map(ConcurrentQueue::pop) else {
            return false;
        };
        match self.locals[index].push(runnable) {
            Ok(()) => true,
            Err(PushError::Closed(runnable) | PushError::Full(runnable)) => {
                self.discard(runnable);
                false
            }
        }
    }

    /// [`Core::push_local`], with a task of the shared queue ahead of one that yields, where that is asked for.
    fn push_local_after_shared(
        &self,
        index: usize,
        runnable: Runnable,
        yielded: bool,
    ) -> Result<Reach, PushError<Runnable>> {
        if yielded
            && self.yields_admit_shared
            && let Ok(waiting) = self.queue.pop()
            // On the queue and not the slot, so that it keeps its place ahead of the one that yielded. It has not
            // yielded itself, and so is not kept among those that have.
            && let Err(PushError::Closed(waiting) | PushError::Full(waiting)) = self.locals[index]
                .push(waiting)
                .inspect(|()| self.note(Event::QueuedLocally))
        {
            self.discard(waiting);
        }
        self.push_local(index, runnable, yielded)
    }

    /// Queues a task on worker `index`: in its slot when it has one and the slot is empty or takes the newest, else on
    /// its queue. A task woken while it ran goes on the queue, so that one that yields does not run again ahead of what
    /// waits there.
    fn push_local(
        &self,
        index: usize,
        runnable: Runnable,
        yielded: bool,
    ) -> Result<Reach, PushError<Runnable>> {
        if yielded && let Some(later) = self.yielded.get(index) {
            later.queue.push(runnable)?;
            self.note(Event::QueuedLocally);
            return Ok(Reach::AnyWorker);
        }
        let in_slot = || {
            self.note(Event::QueuedInSlot);
            if self.private_slots {
                Reach::ItsWorker
            } else {
                Reach::AnyWorker
            }
        };
        let runnable = match self.slots.get(index).filter(|_| !yielded) {
            Some(slot) if self.newest_in_slot => match slot.force_push(runnable) {
                Ok(None) => return Ok(in_slot()),
                Ok(Some(displaced)) => {
                    self.note(Event::QueuedInSlot);
                    displaced
                }
                Err(ForcePushError(runnable)) => return Err(PushError::Closed(runnable)),
            },
            Some(slot) => match slot.push(runnable) {
                Ok(()) => return Ok(in_slot()),
                Err(PushError::Full(runnable)) => runnable,
                Err(closed) => return Err(closed),
            },
            None => runnable,
        };
        self.locals[index].push(runnable)?;
        self.note(Event::QueuedLocally);
        Ok(Reach::AnyWorker)
    }

    /// The next task for worker `index` (or for a caller of a tick, with `None`), looking at the worker's own slot and
    /// queue, then the shared queue, then the slots and queues of the other workers.
    fn find(&self, index: Option<usize>, tick: u32) -> Found {
        let mut closed = true;
        let own = index.filter(|index| *index < self.locals.len());
        if let (Policy::Owned | Policy::Lending, Some(own)) = (self.policy, own) {
            return self.find_owned(own);
        }
        let found = match own {
            Some(own) if tick.is_multiple_of(SHARED_QUEUE_INTERVAL) => {
                take(&self.queue, &mut closed).or_else(|| self.take_own(own, tick, &mut closed))
            }
            Some(own) => self
                .take_own(own, tick, &mut closed)
                .or_else(|| take(&self.queue, &mut closed)),
            None => take(&self.queue, &mut closed),
        };
        let found = found.or_else(|| {
            let start = own.map_or(0, |own| own + 1);
            (0..self.locals.len())
                .map(|offset| (start + offset) % self.locals.len())
                .filter(|victim| Some(*victim) != own)
                // A watched worker keeps its lone task, unless the watcher finds it held.
                .filter(|victim| {
                    own.is_none() || self.watch.is_none() || self.locals[*victim].len() >= LENDABLE
                })
                .find_map(|victim| {
                    take(&self.locals[victim], &mut closed)
                        .inspect(|_| {
                            if let Some(own) = own {
                                self.take_more(own, victim);
                            }
                        })
                        .or_else(|| {
                            self.slots
                                .get(victim)
                                .filter(|_| !self.private_slots)
                                .and_then(|slot| take(slot, &mut closed))
                        })
                        .or_else(|| {
                            self.yielded
                                .get(victim)
                                .and_then(|later| take(&later.queue, &mut closed))
                        })
                })
                .inspect(|_| self.counts.note(own, Event::Stole))
        });
        Found::from(found, closed)
    }

    /// After worker `own` has stolen a task from `victim`'s queue, moves to its own queue the rest of what it is to
    /// take.
    fn take_more(&self, own: usize, victim: usize) {
        if !self.steals_half {
            return;
        }
        let more = (self.locals[victim].len() + 1)
            .div_ceil(2)
            .min(STOLEN_AT_MOST)
            - 1;
        let mut moved = false;
        for _ in 0..more {
            let Ok(runnable) = self.locals[victim].pop() else {
                break;
            };
            if let Err(PushError::Closed(runnable) | PushError::Full(runnable)) =
                self.locals[own].push(runnable)
            {
                self.discard(runnable);
            }
            moved = true;
        }
        // A worker going to sleep can look at both queues while a task is in neither.
        if moved {
            self.wake_a_worker();
        }
    }

    /// The next task for worker `own` when tasks belong to workers: one of its own, or when queues lend, one of a worker
    /// that has [`LENDABLE`] waiting.
    fn find_owned(&self, own: usize) -> Found {
        let mut closed = true;
        let mut found = take(&self.locals[own], &mut closed);
        if found.is_none() && self.policy == Policy::Lending {
            let workers = self.locals.len();
            found = (1..workers)
                .map(|offset| (own + offset) % workers)
                .filter(|victim| self.locals[*victim].len() >= LENDABLE)
                .find_map(|victim| take(&self.locals[victim], &mut closed))
                .inspect(|_| self.counts.note(Some(own), Event::Stole));
        }
        Found::from(found, closed)
    }

    /// Records that worker `index` has a task to run, and wakes another worker if the policy calls for one.
    fn took_a_task(&self, sleeping: &mut usize, index: usize) {
        match self.policy {
            Policy::Free => {
                self.idle.wake_up(sleeping, index);
                // Another worker takes over the queue while this one runs a task that may be long.
                self.wake_a_worker();
            }
            Policy::QueuedHandoff => self.idle.wake_up_and_hand_on(sleeping, index, || {
                self.asks_to_hand_on(
                    !self.queue.is_empty() || self.takeable_queues().any(|queue| !queue.is_empty()),
                )
            }),
            Policy::Selective => {
                self.idle.wake_up(sleeping, index);
                // The write of `woken` above, then the look at the queues.
                fence(Ordering::SeqCst);
                if !self.queue.is_empty() || self.has_queued_locally() || self.can_borrow() {
                    self.wake_a_worker();
                }
            }
            Policy::Owned => self
                .idle
                .wake_up_and_hand_on(sleeping, index, || self.asks_to_hand_on(false)),
            Policy::Lending => self.idle.wake_up_and_hand_on(sleeping, index, || {
                self.asks_to_hand_on(self.has_a_backlog())
            }),
            Policy::Watched => {
                let watch = self.watch.as_ref().expect("made with the policy");
                watch.took(index);
                // With nobody watching, a lone task needs a worker woken to watch over it.
                self.idle.wake_up_and_hand_on(sleeping, index, || {
                    self.asks_to_hand_on(
                        !self.queue.is_empty()
                            || self.has_a_backlog()
                            || (!watch.is_watched() && self.has_queued_locally()),
                    )
                });
            }
        }
    }

    fn has_a_backlog(&self) -> bool {
        self.locals.iter().any(|queue| queue.len() >= LENDABLE)
    }

    fn has_queued_locally(&self) -> bool {
        self.locals.iter().any(|queue| !queue.is_empty())
    }

    /// Whether a task that worker `own` has just queued for itself needs a sleeping worker woken.
    fn needs_a_wake(&self, own: usize, yielded: bool) -> bool {
        // The worker itself takes a lone yielded task next, or takes something else and wakes a worker then.
        if self.policy == Policy::Selective && yielded && self.locals[own].len() < LENDABLE {
            return false;
        }
        self.watch.as_ref().is_none_or(|watch| {
            watch.unwatched_after_a_push() || self.locals[own].len() >= LENDABLE
        })
    }

    /// Ends the calling worker's watch, handing what still waits to another worker.
    fn end_watch(&self) {
        let watch = self
            .watch
            .as_ref()
            .expect("only a watched executor has watchers");
        watch.release();
        if self.has_queued_locally() {
            self.wake_a_worker();
        }
    }

    /// A task of a held worker, if the watcher's time is up and there is one. Ends a watch over nothing.
    fn look(
        &self,
        watcher: &mut Option<Watcher>,
        own: usize,
        cx: &mut Context<'_>,
    ) -> Option<Runnable> {
        let (watch, held) = (self.watch.as_ref()?, watcher.as_mut()?);
        let waiting = |worker: usize| !self.locals[worker].is_empty();
        let found = watch.look(held, own, waiting, cx);
        if !matches!(found, Look::NotYet) {
            self.counts.note(Some(own), Event::Looked);
        }
        match found {
            Look::NotYet | Look::Wait => None,
            Look::Held(worker) => self.locals[worker]
                .pop()
                .ok()
                .inspect(|_| self.counts.note(Some(own), Event::Stole)),
            Look::Quiet => {
                *watcher = None;
                self.end_watch();
                None
            }
        }
    }

    /// A task from worker `own`'s slot and queue. The slot comes first on three turns in four, so that a task parked in
    /// it runs soon and the queue behind it is not held up for long.
    fn take_own(&self, own: usize, tick: u32, closed: &mut bool) -> Option<Runnable> {
        let Some(later) = self.yielded.get(own) else {
            return self.take_woken(own, tick, closed);
        };
        if later.passed_over.load(Ordering::Relaxed) >= self.yielded_waits
            && let Some(runnable) = take(&later.queue, closed)
        {
            later.passed_over.store(0, Ordering::Relaxed);
            return Some(runnable);
        }
        let woken = self.take_woken(own, tick, closed);
        if woken.is_some() && !later.queue.is_empty() {
            later.passed_over.fetch_add(1, Ordering::Relaxed);
            return woken;
        }
        woken.or_else(|| {
            later.passed_over.store(0, Ordering::Relaxed);
            take(&later.queue, closed)
        })
    }

    /// The part of [`Core::take_own`] that is not the yielded tasks.
    fn take_woken(&self, own: usize, tick: u32, closed: &mut bool) -> Option<Runnable> {
        match self.slots.get(own) {
            Some(slot) if !tick.is_multiple_of(SLOT_INTERVAL) => {
                take(slot, closed).or_else(|| take(&self.locals[own], closed))
            }
            Some(slot) => take(&self.locals[own], closed).or_else(|| take(slot, closed)),
            None => take(&self.locals[own], closed),
        }
    }

    /// Wakes one sleeping worker to take a task that was queued, if none has been woken already.
    fn wake_a_worker(&self) {
        self.note(Event::AskedToWake);
        self.idle.wake_one();
    }

    /// Counts the request to wake that follows when `waiting` says that work still waits, and returns `waiting`.
    fn asks_to_hand_on(&self, waiting: bool) -> bool {
        // A wake-up may have been for a task of the executor these workers lend to.
        let waiting = waiting || self.can_borrow();
        if waiting {
            self.note(Event::AskedToWake);
        }
        waiting
    }

    /// Counts `event` against the worker running on this thread.
    #[inline]
    fn note(&self, event: Event) {
        if cfg!(feature = "counters") {
            self.counts.note(self.own_index(), event);
        }
    }

    /// Destroys every task, then closes the queues. They stay open while it does, so that a task that a destructor wakes
    /// is queued like any other and destroyed here in its turn: no task is destroyed inside a schedule function, which
    /// may be running under a lock of whoever woke it. A task is destroyed once, so wake-ups come to an end; spawns
    /// would not, and [`Executor::spawn`] queues nothing once this has begun.
    fn shutdown(&self) {
        // A destructor that shuts the executor down again is inside the call that is doing it.
        let Some(destroying) = Destroying::enter(self.id) else {
            return;
        };
        self.stopping.store(true, Ordering::Release);
        for shard in &self.shards {
            shard.closing.store(true, Ordering::Release);
        }
        // Pairs with the fence in `Registered::poll`: a task that was already scheduled ignores the wake below, so
        // either its poll sees `closing` or this wake sees that the task has started to run.
        fence(Ordering::SeqCst);
        for shard in &self.shards {
            let waiting: Vec<Waker> = {
                let mut entries = lock(&shard.entries);
                entries.wakers.iter_mut().filter_map(Option::take).collect()
            };
            // No lock is held: dropping a task takes its shard's lock to leave the list.
            for waker in waiting {
                waker.wake();
            }
        }
        self.destroy_all(&destroying);
        self.queue.close();
        for local in self.worker_queues() {
            local.close();
        }
        // What was queued while the queues were closing.
        self.destroy_all(&destroying);
        self.idle.wake_all();
    }

    fn destroy_all(&self, destroying: &Destroying) {
        while let Some(runnable) = destroying.next().or_else(|| {
            std::iter::once(&self.queue)
                .chain(self.worker_queues())
                .find_map(|queue| queue.pop().ok())
        }) {
            self.destroy(runnable);
        }
    }

    fn is_stopping(&self) -> bool {
        self.stopping.load(Ordering::Acquire) || self.queue.is_closed()
    }
}

/// Pops a task, noting in `closed` whether the queue is open.
fn take(queue: &ConcurrentQueue<Runnable>, closed: &mut bool) -> Option<Runnable> {
    match queue.pop() {
        Ok(runnable) => Some(runnable),
        Err(PopError::Empty) => {
            *closed = false;
            None
        }
        Err(PopError::Closed) => None,
    }
}

enum Found {
    Task(Runnable),
    /// A task of the executor this one borrows from, and that executor.
    Borrowed((Arc<Core>, Runnable)),
    Empty,
    Closed,
}

impl Found {
    /// What a search gave: a task, or else whether every queue it looked at was closed.
    fn from(task: Option<Runnable>, closed: bool) -> Self {
        match task {
            Some(runnable) => Self::Task(runnable),
            None if closed => Self::Closed,
            None => Self::Empty,
        }
    }
}

/// Per-thread state, in loom's form under `--cfg loom`, where the threads of a model share one operating-system thread.
macro_rules! thread_state {
    ($($(#[$meta:meta])* static $name:ident: $ty:ty = $init:expr;)*) => {
        #[cfg(not(loom))]
        thread_local! { $($(#[$meta])* static $name: $ty = const { $init }; )* }
        #[cfg(loom)]
        loom::thread_local! { $($(#[$meta])* static $name: $ty = $init; )* }
    };
}

thread_state! {
    /// The executor and worker index of the worker running on this thread, while it runs tasks.
    static WORKER: Cell<Option<(usize, usize)>> = Cell::new(None);
    /// Set while the thread is a worker between polls of its [`Run`]: see [`Run::hold_identity`].
    static BETWEEN_POLLS: Cell<bool> = Cell::new(false);
    /// Set inside [`keeping_first`]: whether a task has been kept yet.
    static KEPT: Cell<Option<bool>> = Cell::new(None);
    /// The shard that tasks first polled on this thread are listed in, set while a worker or a tick runs tasks.
    static HOME: RefCell<Option<Arc<Shard>>> = RefCell::new(None);
    /// The worker that tasks spawned on this thread are to belong to, set by [`placed_on`].
    static PLACE: Cell<Option<usize>> = Cell::new(None);
    /// Each executor whose tasks this thread is destroying, with those left for that call to destroy in turn.
    static DESTROYING: RefCell<Vec<(usize, VecDeque<Runnable>)>> = RefCell::new(Vec::new());
}

/// Runs `wake`, in which the first task woken on this worker is queued on it and the later ones on the shared queue,
/// for any worker to take.
pub fn keeping_first<R>(wake: impl FnOnce() -> R) -> R {
    struct Before(Option<bool>);
    impl Drop for Before {
        fn drop(&mut self) {
            KEPT.with(|kept| kept.set(self.0));
        }
    }
    let _before = Before(KEPT.with(|kept| kept.replace(Some(false))));
    wake()
}

/// Marks the thread as destroying tasks of one executor until dropped. A thread that is ending has no list left, and
/// destroys each task where it finds it.
struct Destroying(usize);

impl Destroying {
    /// `None` when the thread is already destroying tasks of executor `id`.
    fn enter(id: usize) -> Option<Self> {
        let listed = DESTROYING.try_with(|list| {
            let mut list = list.borrow_mut();
            let listed = list.iter().any(|(owner, _)| *owner == id);
            if !listed {
                list.push((id, VecDeque::new()));
            }
            listed
        });
        if matches!(listed, Ok(true)) {
            None
        } else {
            Some(Self(id))
        }
    }

    /// Leaves `runnable` for the call already destroying tasks of executor `id`, or gives it back if there is none.
    fn defer(id: usize, runnable: Runnable) -> Option<Runnable> {
        let mut runnable = Some(runnable);
        // A failed access leaves the task with the caller.
        let _ = DESTROYING.try_with(|list| {
            if let Some((_, waiting)) = list.borrow_mut().iter_mut().find(|(owner, _)| *owner == id)
            {
                waiting.extend(runnable.take());
            }
        });
        runnable
    }

    fn next(&self) -> Option<Runnable> {
        DESTROYING
            .try_with(|list| {
                let mut list = list.borrow_mut();
                let (_, waiting) = list.iter_mut().find(|(owner, _)| *owner == self.0)?;
                waiting.pop_front()
            })
            .ok()
            .flatten()
    }
}

impl Drop for Destroying {
    fn drop(&mut self) {
        let left = DESTROYING.try_with(|list| {
            let mut list = list.borrow_mut();
            let at = list.iter().position(|(owner, _)| *owner == self.0)?;
            Some(list.swap_remove(at))
        });
        // Dropped outside the borrow: a task left by a panic is destroyed here.
        drop(left);
    }
}

/// Runs `spawn` so that every task it spawns on an executor with owned queues belongs to worker `worker`, counted modulo
/// the number of workers. Other executors take no notice.
#[doc(hidden)]
pub fn placed_on<R>(worker: usize, spawn: impl FnOnce() -> R) -> R {
    struct Restore(Option<usize>);
    impl Drop for Restore {
        fn drop(&mut self) {
            PLACE.with(|place| place.set(self.0));
        }
    }
    let _restore = Restore(PLACE.with(|place| place.replace(Some(worker))));
    spawn()
}

/// Says which worker the tasks spawned on this thread from now belong to, on an executor with owned queues: until the
/// task now running returns, or until this is said again. `None` leaves it to the executor. Other executors take no
/// notice.
#[doc(hidden)]
pub fn place_next(worker: Option<usize>) {
    PLACE.with(|place| place.set(worker));
}

/// Makes `home` the shard of the current thread, and the thread worker `index` of executor `id`, until dropped.
struct HomeGuard {
    shard: Option<Arc<Shard>>,
    worker: Option<(usize, usize)>,
    between_polls: bool,
}

impl HomeGuard {
    fn enter(id: usize, index: usize, home: &Arc<Shard>) -> Self {
        Self {
            shard: HOME.with(|slot| slot.replace(Some(Arc::clone(home)))),
            worker: WORKER.with(|slot| slot.replace(Some((id, index)))),
            between_polls: BETWEEN_POLLS.with(|slot| slot.replace(false)),
        }
    }

    /// Lists tasks first polled on this thread in `home`, without making the thread a worker: what a task spawns or wakes
    /// goes to the shared queue, which every worker looks at.
    fn enter_unbound(home: &Arc<Shard>) -> Self {
        Self {
            shard: HOME.with(|slot| slot.replace(Some(Arc::clone(home)))),
            worker: WORKER.with(|slot| slot.replace(None)),
            between_polls: BETWEEN_POLLS.with(|slot| slot.replace(false)),
        }
    }
}

impl Drop for HomeGuard {
    fn drop(&mut self) {
        HOME.with(|slot| *slot.borrow_mut() = self.shard.take());
        WORKER.with(|slot| slot.set(self.worker));
        BETWEEN_POLLS.with(|slot| slot.set(self.between_polls));
    }
}

/// What [`Run::hold_identity`] returns. It restores what the thread was when dropped, on the same thread.
pub struct Identity {
    worker: Option<(usize, usize)>,
    between_polls: bool,
    // What it restores belongs to the thread that made it.
    _this_thread: PhantomData<*const ()>,
}

impl Drop for Identity {
    fn drop(&mut self) {
        WORKER.with(|slot| slot.set(self.worker));
        BETWEEN_POLLS.with(|slot| slot.set(self.between_polls));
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
                shard.remove(index);
            }
        }
    }
}

impl<F: Future> Future for Registered<F> {
    type Output = F::Output;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<F::Output> {
        let this = self.project();
        match this.entry {
            None => {
                let shard = HOME
                    .with(|slot| slot.borrow().clone())
                    .expect("a task is polled by a worker or a tick, which set the shard");
                match shard.insert(cx.waker()) {
                    Some(index) => *this.entry = Some((shard, index)),
                    None => {
                        // The executor has shut down: waking the task on its closed queue drops it.
                        cx.waker().wake_by_ref();
                        return Poll::Pending;
                    }
                }
            }
            Some((shard, _)) => {
                // A worker may have taken this task before shutdown woke the listed tasks, and that wake does nothing
                // to a task that is already scheduled: the task must not wait for a wake that never comes.
                fence(Ordering::SeqCst);
                if shard.closing.load(Ordering::Relaxed) {
                    cx.waker().wake_by_ref();
                    return Poll::Pending;
                }
            }
        }
        this.inner.poll(cx)
    }
}

pub use turn::Turn;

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
        Self::build(shards, false, false, Policy::Free)
    }

    /// An executor with `workers` registry shards and a queue for each worker; see the crate documentation.
    ///
    /// # Panics
    ///
    /// If `workers` is zero.
    #[must_use]
    pub fn with_local_queues(workers: usize) -> Self {
        Self::build(workers, true, false, Policy::Free)
    }

    /// An executor like [`Executor::with_local_queues`] in which each worker also has a slot for one task. The slot takes
    /// the task a running task spawns or wakes while it is empty, other than one woken while it was running, the worker runs it before its queue, and an idle worker
    /// may take it as it may take a queued one. This is a scheduling policy under measurement.
    ///
    /// # Panics
    ///
    /// If `workers` is zero.
    #[doc(hidden)]
    #[must_use]
    pub fn with_stealable_slots(workers: usize) -> Self {
        Self::build(workers, true, true, Policy::Free)
    }

    /// An executor like [`Executor::with_local_queues`] in which a worker that takes a task wakes another only if it had
    /// been sleeping and a task still waits. This is a scheduling policy under measurement.
    ///
    /// # Panics
    ///
    /// If `workers` is zero.
    #[doc(hidden)]
    #[must_use]
    pub fn with_queued_handoff(workers: usize) -> Self {
        Self::build(workers, true, false, Policy::QueuedHandoff)
    }

    /// An executor like [`Executor::with_local_queues`] that asks to wake a worker only for work that would otherwise
    /// wait: a worker that takes a task wakes another only while something is still queued, and a task that yields and
    /// is alone on its worker's queue wakes nobody. This is a scheduling policy under measurement.
    ///
    /// # Panics
    ///
    /// If `workers` is zero.
    #[doc(hidden)]
    #[must_use]
    pub fn with_selective_wakes(workers: usize) -> Self {
        Self::build(workers, true, false, Policy::Selective)
    }

    /// An executor in which each task belongs to one of `workers` workers; see the crate documentation. Each worker must
    /// drive exactly one [`Executor::run`], or the tasks of a missing one wait until shutdown. This is a scheduling policy under measurement.
    ///
    /// # Panics
    ///
    /// If `workers` is zero.
    #[doc(hidden)]
    #[must_use]
    pub fn with_owned_queues(workers: usize) -> Self {
        Self::build(workers, true, false, Policy::Owned)
    }

    /// An executor like [`Executor::with_owned_queues`] in which idle workers borrow from a worker with a backlog. This is
    /// a scheduling policy under measurement.
    ///
    /// # Panics
    ///
    /// If `workers` is zero.
    #[doc(hidden)]
    #[must_use]
    pub fn with_lending_queues(workers: usize) -> Self {
        Self::build(workers, true, false, Policy::Lending)
    }

    /// An executor like [`Executor::with_local_queues`] in which a task queued alone on its worker's queue wakes nobody
    /// while another worker watches. The watcher wakes every `period`, waiting on `timer`, and runs the task of a worker
    /// that has taken none since it last looked, so one held worker delays that task by up to two periods and however late
    /// the timer and the watcher run. Workers held at the same time are rescued one watch after another.
    /// The watch stops when nothing is queued and
    /// nothing has been taken since it last looked. This is a scheduling policy under measurement.
    ///
    /// # Panics
    ///
    /// If `workers` or `period` is zero.
    #[doc(hidden)]
    #[must_use]
    pub fn with_watched_queues<F>(
        workers: usize,
        period: Duration,
        timer: impl Fn(Duration) -> F + Send + Sync + 'static,
    ) -> Self
    where
        F: Future<Output = ()> + Send + 'static,
    {
        assert!(!period.is_zero(), "a watcher that does not wait would spin");
        let mut executor = Self::build(workers, true, false, Policy::Watched);
        let core = Arc::get_mut(&mut executor.core).expect("nothing else holds it yet");
        core.watch = Some(Watch::new(workers, period, move |period| {
            Box::pin(timer(period))
        }));
        executor
    }

    /// Sets how long each worker's turn is, with the clock a timed turn reads. A turn is 200 tasks unless set. This is
    /// a scheduling policy under measurement.
    ///
    /// # Panics
    ///
    /// If the executor already has workers or tasks.
    #[doc(hidden)]
    #[must_use]
    pub fn with_turns(mut self, turn: Turn, now: fn() -> Instant) -> Self {
        let core =
            Arc::get_mut(&mut self.core).expect("set before anything else holds the executor");
        core.budget = Budget {
            turn,
            now: (!matches!(turn, Turn::Tasks(_))).then_some(now),
        };
        self
    }

    /// When a task woken while it ran, as one that yields is, goes back on its worker's queue, one task of the shared
    /// queue goes on it first. A worker otherwise takes from the shared queue only every 61st task while its own holds
    /// any, so what waits there behind a queue that never empties waits long. Tasks that wake one another without
    /// yielding can keep a queue from emptying too, and this does nothing for that. It has no effect where tasks belong
    /// to workers. This is a scheduling policy under measurement.
    ///
    /// # Panics
    ///
    /// If the executor already has workers or tasks.
    #[doc(hidden)]
    #[must_use]
    pub fn with_yields_admitting_shared(mut self) -> Self {
        let core =
            Arc::get_mut(&mut self.core).expect("set before anything else holds the executor");
        core.yields_admit_shared = true;
        self
    }

    /// Makes tasks woken from elsewhere run ahead of a worker's tasks that yielded. Those that yielded keep their order,
    /// and the next of them runs once `waits` others have gone ahead of it. A task woken while it ran counts as one that
    /// yielded. It is for the queued hand-off.
    ///
    /// # Panics
    ///
    /// If `waits` is zero, the executor is not one of [`Executor::with_queued_handoff`], or it already has workers or
    /// tasks.
    #[doc(hidden)]
    #[must_use]
    pub fn with_yielded_waiting(mut self, waits: usize) -> Self {
        let core =
            Arc::get_mut(&mut self.core).expect("set before anything else holds the executor");
        assert!(waits > 0, "a yielded task waits behind at least one other");
        assert!(
            core.policy == Policy::QueuedHandoff,
            "yielded tasks wait only under the queued hand-off"
        );
        core.yielded = (0..core.locals.len())
            .map(|_| Yielded {
                queue: ConcurrentQueue::unbounded(),
                passed_over: AtomicUsize::new(0),
            })
            .collect();
        core.yielded_waits = waits;
        self
    }

    /// Gives each worker a slot for the task a running task spawns or wakes, which the worker runs before its queue;
    /// a slot the executor already has is changed to `slot`. This is a scheduling policy under measurement.
    ///
    /// # Panics
    ///
    /// If the executor is not one of [`Executor::with_local_queues`], [`Executor::with_stealable_slots`] or
    /// [`Executor::with_queued_handoff`], if `slot` is private and it is not the queued hand-off, or if it already has
    /// workers or tasks.
    #[doc(hidden)]
    #[must_use]
    pub fn with_next_task_slot(mut self, slot: NextTask) -> Self {
        let core =
            Arc::get_mut(&mut self.core).expect("set before anything else holds the executor");
        assert!(
            matches!(core.policy, Policy::Free | Policy::QueuedHandoff) && !core.locals.is_empty(),
            "a next-task slot is added only to workers' queues that wake freely or hand on"
        );
        assert!(
            slot == NextTask::Shared || core.policy == Policy::QueuedHandoff,
            "a worker that wakes another at every take would wake it for a slot it cannot take from"
        );
        core.slots = (0..core.locals.len())
            .map(|_| ConcurrentQueue::bounded(1))
            .collect();
        core.private_slots = slot == NextTask::Private;
        self
    }

    /// The newest task takes a worker's next-task slot, and the one that was there goes on the queue. This is a
    /// scheduling policy under measurement.
    ///
    /// # Panics
    ///
    /// If the executor has no next-task slot, or already has workers or tasks.
    #[doc(hidden)]
    #[must_use]
    pub fn with_newest_in_slot(mut self) -> Self {
        let core =
            Arc::get_mut(&mut self.core).expect("set before anything else holds the executor");
        assert!(!core.slots.is_empty(), "there is no next-task slot to take");
        core.newest_in_slot = true;
        self
    }

    /// A worker that steals from another's queue takes up to half of it, at most [`STOLEN_AT_MOST`] tasks, and keeps
    /// the ones it does not run next on its own queue.
    #[must_use]
    pub fn with_half_stealing(mut self) -> Self {
        let core =
            Arc::get_mut(&mut self.core).expect("set before anything else holds the executor");
        assert!(
            !matches!(core.policy, Policy::Owned | Policy::Lending) && !core.locals.is_empty(),
            "half is stolen only from workers' queues that any worker may take from"
        );
        core.steals_half = true;
        self
    }

    fn build(shards: usize, local_queues: bool, slots: bool, policy: Policy) -> Self {
        assert!(shards > 0, "an executor has at least one registry shard");
        Self {
            core: Arc::new(Core {
                id: NEXT_EXECUTOR.fetch_add(1, Ordering::Relaxed),
                policy,
                queue: ConcurrentQueue::unbounded(),
                locals: if local_queues {
                    (0..shards).map(|_| ConcurrentQueue::unbounded()).collect()
                } else {
                    Vec::new()
                },
                slots: if slots {
                    (0..shards).map(|_| ConcurrentQueue::bounded(1)).collect()
                } else {
                    Vec::new()
                },
                watch: None,
                budget: Budget::default(),
                private_slots: false,
                newest_in_slot: false,
                yields_admit_shared: false,
                yielded: Vec::new(),
                yielded_waits: 0,
                steals_half: false,
                idle: Idle::new(shards),
                shards: (0..shards).map(|_| Arc::new(Shard::default())).collect(),
                next_home: AtomicUsize::new(0),
                next_runner: AtomicUsize::new(0),
                discard: OnceLock::new(),
                source: OnceLock::new(),
                lent: Count::new(0),
                borrower: OnceLock::new(),
                running: Count::new(0),
                counts: Counts::new(shards),
                stopping: AtomicBool::new(false),
            }),
        }
    }

    /// Spawns a task. After shutdown the task is dropped at once, inside this call, and its handle reports it cancelled:
    /// a caller that holds a lock which the future's destructor takes deadlocks, as it would by dropping the future.
    pub fn spawn<T: Send + 'static>(
        &self,
        future: impl Future<Output = T> + Send + 'static,
    ) -> Task<T> {
        let core = Arc::clone(&self.core);
        // Two schedule functions, so that a task carries its owner only where tasks have one.
        let (runnable, task) = match self.core.owner_of_a_new_task() {
            None => allocate(
                future,
                WithInfo(move |runnable: Runnable, info: ScheduleInfo| {
                    core.push(runnable, info.woken_while_running);
                }),
            ),
            Some(owner) => allocate(
                future,
                WithInfo(move |runnable: Runnable, info: ScheduleInfo| {
                    core.push_owned(owner, runnable, info.woken_while_running);
                }),
            ),
        };
        // Once shutdown has begun the task is destroyed here: queued, spawns from other threads could keep shutdown
        // running for ever, and after it the schedule function would have to destroy the task itself.
        if self.core.is_stopping() {
            self.core.discard(runnable);
        } else {
            runnable.schedule();
        }
        task
    }

    /// What the executor has done since it was made, as a name and a total for each thing counted.
    #[cfg(feature = "counters")]
    #[doc(hidden)]
    #[must_use]
    pub fn counts(&self) -> Vec<(&'static str, u64)> {
        let wakes = ("wake_ups", self.core.idle.wakes() as u64);
        self.core.counts.totals().chain([wakes]).collect()
    }

    /// How many wake-ups the executor has issued to have queued work run.
    #[doc(hidden)]
    #[must_use]
    pub fn wake_ups(&self) -> usize {
        self.core.idle.wakes()
    }

    /// Sets what destroys a task that the executor discards instead of running, once. It runs on whichever thread found
    /// the executor closed: the one that shuts it down, a worker that takes a task after that, a thread that spawns after
    /// it, or a cleanup thread, for a task woken as the queues closed. Dropping the task drops its future, so a user of the executor gives the
    /// future the context it expects here. Returns whether this call set it; the first one stays.
    pub fn on_discard(&self, discard: impl Fn(Runnable) + Send + Sync + 'static) -> bool {
        self.core.discard.set(Box::new(discard)).is_ok()
    }

    /// Runs one queued task, if there is one, on the current thread. The caller is not a worker: what the task spawns or
    /// wakes goes to the shared queue.
    pub fn try_tick(&self) -> bool {
        let home = self.core.a_shard();
        let _home = HomeGuard::enter_unbound(&home);
        match self.core.find(None, 1) {
            Found::Task(runnable) => {
                // A task taken after shutdown began is dropped, not run.
                if self.core.is_stopping() {
                    self.core.discard(runnable);
                } else {
                    self.core.counts.note(None, Event::Ran);
                    runnable.run();
                }
                true
            }
            // A tick borrows nothing.
            Found::Borrowed(_) | Found::Empty | Found::Closed => false,
        }
    }

    /// On a worker thread of this executor with private slots: moves what waits in the slot to where any worker may take
    /// it, and stops the thread being that worker until the guard is dropped. For a thread about to block inside a poll,
    /// which would otherwise hold the task it may be waiting for. Returns `None` on any other thread or executor.
    #[must_use]
    pub fn leave_identity(&self) -> Option<Identity> {
        let index = self.core.own_index().filter(|_| self.core.private_slots)?;
        if self.core.give_up_slot(index) {
            self.core.wake_a_worker();
        }
        Some(Identity {
            worker: WORKER.with(|slot| slot.replace(None)),
            between_polls: BETWEEN_POLLS.with(|slot| slot.replace(false)),
            _this_thread: PhantomData,
        })
    }

    /// A future that runs tasks until the executor shuts down. Each worker drives one, for example with
    /// `async_io::block_on`, which also lets the worker wait in the I/O reactor while it has nothing to run.
    #[must_use]
    pub fn run(&self) -> Run {
        let index = self.core.next_runner.fetch_add(1, Ordering::Relaxed) % self.core.shards.len();
        Run {
            core: Arc::clone(&self.core),
            index,
            home: Arc::clone(&self.core.shards[index]),
            ticks: 0,
            pace: Pace::default(),
            sleeping: 0,
            watcher: None,
        }
    }

    /// Lets idle workers of `borrower` run tasks waiting here while every worker here is running one, at most `most` at
    /// once. Taking them is opportunistic: a task not taken is run here as before. Set it before either executor's workers
    /// start, from one thread. An executor lends to one borrower and borrows from one source: a call for one that already
    /// does changes nothing. Only tasks on the shared queue are taken.
    pub fn lend_to(&self, borrower: &Executor, most: usize) {
        if self.core.borrower.get().is_none()
            && borrower
                .core
                .source
                .set((Arc::downgrade(&self.core), most))
                .is_ok()
        {
            let _ = self.core.borrower.set(Arc::downgrade(&borrower.core));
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
        self.core.stopping.load(Ordering::Acquire)
    }

    /// How many tasks are listed in the registry: the ones that have been polled and not yet dropped.
    #[must_use]
    pub fn registered(&self) -> usize {
        self.core.shards.iter().map(|shard| shard.live()).sum()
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

/// Allocates a task around `future` that `schedule` queues each time it is woken.
fn allocate<T: Send + 'static>(
    future: impl Future<Output = T> + Send + 'static,
    schedule: impl Schedule + Send + Sync + 'static,
) -> (Runnable, Task<T>) {
    Builder::new().propagate_panic(true).spawn(
        |()| Registered {
            inner: future,
            entry: None,
        },
        schedule,
    )
}

/// The future that [`Executor::run`] returns.
pub struct Run {
    core: Arc<Core>,
    index: usize,
    home: Arc<Shard>,
    ticks: u32,
    pace: Pace,
    /// This worker's id among the sleepers, or zero while it is awake.
    sleeping: usize,
    /// Set while this worker is the watcher.
    watcher: Option<Watcher>,
}

impl Run {
    /// Takes this worker off the sleepers while its thread does something other than poll this future, which may itself
    /// drive the executor. Its next poll looks for work before it sleeps again. A wake-up it had been given passes to
    /// another worker only while work waits: passed on regardless, two threads driving one executor would wake each other
    /// for ever.
    pub fn step_away(&mut self) {
        let core = &self.core;
        // This worker's slot, and that of the worker whose thread this is, where a task on it polls a run of its own.
        let own = core.own_index().filter(|own| *own != self.index);
        if core.give_up_slot(self.index) | own.is_some_and(|own| core.give_up_slot(own)) {
            core.wake_a_worker();
        }
        core.idle
            .wake_up_and_hand_on(&mut self.sleeping, self.index, || {
                !core.queue.is_empty() || core.takeable_queues().any(|queue| !queue.is_empty())
            });
    }

    /// Makes the current thread this worker, between polls of this future as well, until the guard is dropped. A task
    /// woken on the thread between polls, as by an I/O reactor that the thread drives while it waits, is then queued on
    /// this worker, which is woken to run it, where it would otherwise go to the shared queue and wake another. The
    /// thread must be the one that polls this future.
    #[must_use]
    pub fn hold_identity(&self) -> Identity {
        Identity {
            worker: WORKER.with(|slot| slot.replace(Some((self.core.id, self.index)))),
            between_polls: BETWEEN_POLLS.with(|slot| slot.replace(true)),
            _this_thread: PhantomData,
        }
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        if self.core.give_up_slot(self.index) {
            self.core.wake_a_worker();
        }
        self.core.idle.leave(&mut self.sleeping, self.index);
        if self.watcher.take().is_some() {
            self.core.end_watch();
        }
    }
}

impl Future for Run {
    type Output = ();

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        let this = self.get_mut();
        // A run polled from a task of another worker takes over its thread, and what that worker's private slot holds
        // would wait for this one.
        if let Some(outer) = this.core.own_index().filter(|outer| *outer != this.index)
            && this.core.give_up_slot(outer)
        {
            this.core.wake_a_worker();
        }
        let _home = HomeGuard::enter(this.core.id, this.index, &this.home);
        this.pace.start();
        // Set when this poll gave up a watch over nothing: claiming it again at once would keep the timer running.
        // A task queued since then has to be watched all the same, for a wake-up for it may have reached only this
        // worker.
        let mut quiet = false;
        loop {
            this.ticks = this.ticks.wrapping_add(1);
            let watching = this.watcher.is_some();
            let held = this.core.look(&mut this.watcher, this.index, cx);
            quiet |= watching && this.watcher.is_none();
            let found = match held {
                Some(runnable) => Found::Task(runnable),
                None => match this.core.find(Some(this.index), this.ticks) {
                    Found::Empty => this.core.borrow().map_or(Found::Empty, Found::Borrowed),
                    found => found,
                },
            };
            match found {
                Found::Task(runnable) => {
                    this.core.took_a_task(&mut this.sleeping, this.index);
                    // A worker with a task to run no longer watches.
                    if this.watcher.take().is_some() {
                        this.core.end_watch();
                    }
                    // A task taken after shutdown began is dropped, not run.
                    if this.core.is_stopping() {
                        this.core.discard(runnable);
                    } else {
                        this.core.note(Event::Ran);
                        this.pace.before(&this.core.budget);
                        let counted = this.core.borrower.get().is_some();
                        if counted {
                            this.core.running.fetch_add(1, Ordering::SeqCst);
                            if !this.core.queue.is_empty() {
                                this.core.ask_borrower();
                            }
                        }
                        runnable.run();
                        if counted {
                            this.core.running.fetch_sub(1, Ordering::SeqCst);
                        }
                        // What a task said of its own spawns does not hold for the next task's.
                        if matches!(this.core.policy, Policy::Owned | Policy::Lending) {
                            place_next(None);
                        }
                    }
                    if this.pace.after(&this.core.budget) {
                        cx.waker().wake_by_ref();
                        return Poll::Pending;
                    }
                }
                Found::Borrowed((source, runnable)) => {
                    this.core.took_a_task(&mut this.sleeping, this.index);
                    if this.watcher.take().is_some() {
                        this.core.end_watch();
                    }
                    this.pace.before(&this.core.budget);
                    this.core.run_borrowed(&source, runnable);
                    if this.pace.after(&this.core.budget) {
                        cx.waker().wake_by_ref();
                        return Poll::Pending;
                    }
                }
                Found::Closed => {
                    this.core.idle.wake_up(&mut this.sleeping, this.index);
                    return Poll::Ready(());
                }
                Found::Empty => {
                    if this.watcher.is_none() && (!quiet || this.core.has_queued_locally()) {
                        this.watcher = this.core.watch.as_ref().and_then(|watch| watch.claim(cx));
                    }
                    let was_sleeping = this.sleeping != 0;
                    // Sleep, then look at the queues again, so that a task queued in between is not missed.
                    if !this
                        .core
                        .idle
                        .sleep(&mut this.sleeping, this.index, cx.waker())
                    {
                        this.core.note(Event::Slept);
                        return Poll::Pending;
                    }
                    // A worker that was already listed looks again only because its waker was taken.
                    if was_sleeping {
                        this.core.note(Event::WokenForNothing);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::future::{pending, poll_fn};
    use std::pin::pin;
    use std::sync::atomic::AtomicBool;

    use super::*;

    /// Sends the thread that destroys it, having taken `held` first.
    #[cfg(not(loom))]
    struct DestroyedUnder {
        held: Arc<Mutex<()>>,
        destroyed_on: std::sync::mpsc::Sender<std::thread::ThreadId>,
    }

    #[cfg(not(loom))]
    impl Drop for DestroyedUnder {
        fn drop(&mut self) {
            // Poisoned or not, taking it is what a destructor might do.
            drop(lock(&self.held));
            let _ = self.destroyed_on.send(std::thread::current().id());
        }
    }

    /// A wake that finds the queues closed may be running under a lock of whoever woke the task, so the task's
    /// destructor, which may take that lock, does not run inside it.
    // Outside a model, loom's types cannot be used.
    #[cfg(not(loom))]
    #[test]
    #[allow(clippy::disallowed_methods)]
    fn a_wake_that_finds_the_queues_closed_destroys_no_task_inside_it() {
        // From a thread of its own, onto the shared queue; then from a worker, onto its own queue.
        closed_under_a_waker(Executor::new(1), false);
        closed_under_a_waker(Executor::with_local_queues(1), true);
        closed_under_a_waker(Executor::with_owned_queues(1), false);
    }

    #[cfg(not(loom))]
    #[allow(clippy::disallowed_methods)]
    fn closed_under_a_waker(executor: Executor, on_a_worker: bool) {
        let held = Arc::new(Mutex::new(()));
        let (destroyed_on, destroyed) = std::sync::mpsc::channel();
        let slot = Arc::new(Mutex::new(None));
        let (guard, kept) = (
            DestroyedUnder {
                held: Arc::clone(&held),
                destroyed_on,
            },
            Arc::clone(&slot),
        );
        let task = executor.spawn(async move {
            let _guard = guard;
            poll_fn(|cx| {
                *lock(&kept) = Some(cx.waker().clone());
                std::task::Poll::<()>::Pending
            })
            .await;
        });
        assert!(executor.try_tick());
        // The moment in shutdown that the wake below races.
        executor.core.queue.close();
        executor.core.worker_queues().for_each(|queue| {
            queue.close();
        });
        let id = executor.core.id;
        let waker: std::task::Waker = lock(&slot).take().expect("the task left its waker");
        // A thread of its own, so that a wake that destroyed the task would be seen as stuck and not hang the test.
        let waking = std::thread::spawn(move || {
            if on_a_worker {
                WORKER.set(Some((id, 0)));
            }
            let _held = lock(&held);
            waker.wake();
            std::thread::current().id()
        });
        let destroyed_on = destroyed
            .recv_timeout(std::time::Duration::from_secs(10))
            .expect("the task is destroyed");
        assert_ne!(destroyed_on, waking.join().expect("the wake returns"));
        drop(task);
    }

    /// With no thread to be had, the task waits, and the next one left has both destroyed.
    // Outside a model, loom's types cannot be used.
    #[cfg(not(loom))]
    #[test]
    fn a_task_left_when_no_thread_can_start_is_destroyed_with_the_next() {
        let (destroyed_on, destroyed) = std::sync::mpsc::channel();
        let waiting = || {
            let executor = Executor::new(1);
            let slot = Arc::new(Mutex::new(None));
            let (guard, kept) = (
                DestroyedUnder {
                    held: Arc::default(),
                    destroyed_on: destroyed_on.clone(),
                },
                Arc::clone(&slot),
            );
            executor
                .spawn(async move {
                    let _guard = guard;
                    poll_fn(|cx| {
                        *lock(&kept) = Some(cx.waker().clone());
                        std::task::Poll::<()>::Pending
                    })
                    .await;
                })
                .detach();
            assert!(executor.try_tick());
            executor.core.queue.close();
            let waker: std::task::Waker = lock(&slot).take().expect("the task left its waker");
            waker
        };
        cleanup::tests::REFUSED.set(true);
        waiting().wake();
        // The queue is the process's, so another test's wake may destroy the first before the second does.
        cleanup::tests::REFUSED.set(false);
        waiting().wake();
        for _ in 0..2 {
            destroyed
                .recv_timeout(std::time::Duration::from_secs(10))
                .expect("both are destroyed");
        }
    }

    struct Flag(Arc<AtomicBool>);

    /// The order in which worker 0 takes what was queued on it: one task that yielded, then three woken.
    fn taken_in_turn(executor: &Executor) -> Vec<usize> {
        let order = Arc::new(Mutex::new(Vec::new()));
        for task in 0..4 {
            let order = Arc::clone(&order);
            let (runnable, handle) =
                async_task::spawn(async move { lock(&order).push(task) }, |_: Runnable| {});
            handle.detach();
            assert!(executor.core.push_local(0, runnable, task == 0).is_ok());
        }
        let mut closed = false;
        let mut tick = 1;
        while let Some(runnable) = executor.core.take_own(0, tick, &mut closed) {
            runnable.run();
            tick += 1;
        }
        lock(&order).clone()
    }

    /// A runnable that notes `task` when it runs.
    fn noting(order: &Arc<Mutex<Vec<usize>>>, task: usize) -> Runnable {
        let order = Arc::clone(order);
        let (runnable, handle) =
            async_task::spawn(async move { lock(&order).push(task) }, |_: Runnable| {});
        handle.detach();
        runnable
    }

    #[test]
    fn a_task_admitted_at_a_yield_is_not_held_with_those_that_yielded() {
        let executor = Executor::with_queued_handoff(1)
            .with_yielded_waiting(8)
            .with_yields_admitting_shared();
        let order = Arc::new(Mutex::new(Vec::new()));
        assert!(executor.core.push_local(0, noting(&order, 0), true).is_ok());
        assert!(executor.core.queue.push(noting(&order, 1)).is_ok());
        let second = noting(&order, 2);
        assert!(
            executor
                .core
                .push_local_after_shared(0, second, true)
                .is_ok()
        );
        let mut closed = false;
        while let Some(runnable) = executor.core.take_own(0, 1, &mut closed) {
            runnable.run();
        }
        assert_eq!(*lock(&order), [1, 0, 2]);
    }

    #[test]
    fn a_worker_takes_what_another_holds_among_its_yielded_tasks() {
        let executor = Executor::with_queued_handoff(2).with_yielded_waiting(8);
        let order = Arc::new(Mutex::new(Vec::new()));
        assert!(executor.core.push_local(0, noting(&order, 0), true).is_ok());
        let Found::Task(runnable) = executor.core.find(Some(1), 1) else {
            panic!("nothing to steal");
        };
        runnable.run();
        assert_eq!(*lock(&order), [0]);
    }

    #[test]
    fn woken_tasks_go_ahead_of_a_yielded_one_only_so_far() {
        let plain = Executor::with_queued_handoff(1);
        assert_eq!(taken_in_turn(&plain), [0, 1, 2, 3]);
        for (waits, order) in [(1, [1, 0, 2, 3]), (2, [1, 2, 0, 3]), (8, [1, 2, 3, 0])] {
            let executor = Executor::with_queued_handoff(1).with_yielded_waiting(waits);
            assert_eq!(taken_in_turn(&executor), order, "behind at most {waits}");
        }
    }

    impl Drop for Flag {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }

    /// A task woken on a worker's thread between polls of its run loop, as by a reactor the thread drives, is queued on
    /// that worker, and the worker is woken for it.
    #[test]
    fn a_task_woken_between_polls_is_queued_on_the_worker_and_wakes_it() {
        #[derive(Default)]
        struct Wakes(AtomicUsize);
        impl std::task::Wake for Wakes {
            fn wake(self: Arc<Self>) {
                self.0.fetch_add(1, Ordering::SeqCst);
            }
        }
        let executor = Executor::with_local_queues(2);
        let task = Arc::new(std::sync::Mutex::new(None));
        let keep = Arc::clone(&task);
        let polls = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&polls);
        executor
            .spawn(poll_fn(move |cx| {
                *keep.lock().unwrap() = Some(cx.waker().clone());
                counted.fetch_add(1, Ordering::SeqCst);
                Poll::<()>::Pending
            }))
            .detach();
        let wakes = Arc::new(Wakes::default());
        let waker = Waker::from(Arc::clone(&wakes));
        let mut cx = Context::from_waker(&waker);
        let mut run = std::pin::pin!(executor.run());
        let identity = run.hold_identity();
        assert!(run.as_mut().poll(&mut cx).is_pending());
        task.lock().unwrap().take().expect("polled").wake();
        assert_eq!(executor.core.queue.len(), 0);
        assert_eq!(wakes.0.load(Ordering::SeqCst), 1);
        assert!(run.as_mut().poll(&mut cx).is_pending());
        assert_eq!(polls.load(Ordering::SeqCst), 2);
        drop(identity);
        assert!(executor.core.own_index().is_none());
    }

    #[test]
    fn a_steal_takes_one_task_or_half_of_the_queue_and_at_most_thirty_two() {
        for (executor, queued, moved) in [
            (Executor::with_local_queues(2), 10, 0),
            (Executor::with_local_queues(2).with_half_stealing(), 1, 0),
            (Executor::with_local_queues(2).with_half_stealing(), 10, 4),
            (Executor::with_local_queues(2).with_half_stealing(), 100, 31),
        ] {
            let run = pin!(executor.run());
            let identity = run.hold_identity();
            for _ in 0..queued {
                executor.spawn(async {}).detach();
            }
            drop(identity);
            let Found::Task(stolen) = executor.core.find(Some(1), 1) else {
                panic!("nothing to steal");
            };
            assert_eq!(executor.core.locals[1].len(), moved, "{queued} queued");
            assert_eq!(executor.core.locals[0].len(), queued - 1 - moved);
            drop(stolen);
        }
    }

    /// A worker going to sleep can look at both queues while a moved task is in neither, so the move wakes it, as
    /// queueing a task does.
    #[test]
    fn a_steal_that_moves_tasks_wakes_a_sleeping_worker() {
        for (executor, woken) in [
            (Executor::with_queued_handoff(3), 0),
            (Executor::with_queued_handoff(3).with_half_stealing(), 1),
        ] {
            let run = pin!(executor.run());
            let identity = run.hold_identity();
            for _ in 0..10 {
                executor.spawn(async {}).detach();
            }
            drop(identity);
            let mut sleeping = 0;
            while executor.core.idle.sleep(&mut sleeping, 2, Waker::noop()) {}
            let before = executor.core.idle.wakes();
            let Found::Task(stolen) = executor.core.find(Some(1), 1) else {
                panic!("nothing to steal");
            };
            assert_eq!(executor.core.idle.wakes() - before, woken);
            drop(stolen);
            executor.core.idle.leave(&mut sleeping, 2);
        }
    }

    #[test]
    fn keeping_first_queues_one_woken_task_on_the_worker_and_the_rest_shared() {
        let executor = Executor::with_local_queues(2);
        let mut run = pin!(executor.run());
        let mut cx = Context::from_waker(Waker::noop());
        let wakers = Arc::new(Mutex::new(Vec::new()));
        for _ in 0..3 {
            let wakers = Arc::clone(&wakers);
            let mut registered = false;
            executor
                .spawn(poll_fn(move |cx| {
                    if !registered {
                        registered = true;
                        wakers.lock().unwrap().push(cx.waker().clone());
                    }
                    Poll::<()>::Pending
                }))
                .detach();
        }
        let identity = run.hold_identity();
        while wakers.lock().unwrap().len() < 3 {
            assert!(run.as_mut().poll(&mut cx).is_pending());
        }
        assert_eq!(executor.core.queue.len(), 0);
        keeping_first(|| wakers.lock().unwrap().drain(..).for_each(Waker::wake));
        assert_eq!(executor.core.queue.len(), 2);
        assert_eq!(executor.core.waiting_for(0), 1);
        drop(identity);
    }

    /// What a task spawns during a tick goes to the shared queue, which every worker looks at: the caller is not a worker.
    #[test]
    fn a_task_spawned_during_a_tick_goes_to_the_shared_queue() {
        let executor = Arc::new(Executor::with_local_queues(2));
        let inner = Arc::clone(&executor);
        executor
            .spawn(async move { inner.spawn(async {}).detach() })
            .detach();
        assert!(executor.try_tick());
        assert_eq!(executor.core.queue.len(), 1);
        assert!(executor.core.locals.iter().all(|local| local.is_empty()));
    }

    /// A task that is taken from the queue once shutdown has closed it is dropped, and its future is never polled.
    #[test]
    fn a_task_taken_after_shutdown_began_is_not_run() {
        let executor = Executor::new(1);
        let polled = Arc::new(AtomicBool::new(false));
        let dropped = Arc::new(AtomicBool::new(false));
        let (flag, seen) = (Flag(Arc::clone(&dropped)), Arc::clone(&polled));
        executor
            .spawn(async move {
                let _flag = flag;
                seen.store(true, Ordering::SeqCst);
            })
            .detach();
        // Closing the queue alone leaves the task in it, as it is for a worker that has already taken it.
        executor.core.queue.close();
        assert!(executor.try_tick());
        assert!(
            !polled.load(Ordering::SeqCst),
            "the task ran after the queue closed"
        );
        assert!(
            dropped.load(Ordering::SeqCst),
            "the task's future was not dropped"
        );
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
        let home = executor.core.a_shard();
        let _home = HomeGuard::enter(executor.core.id, 0, &home);
        runnable.run();
        assert!(dropped.load(Ordering::SeqCst));
        assert_eq!(executor.registered(), 0);
    }

    /// A listed task that was woken and taken by a worker before shutdown, then polled after it, is dropped by that
    /// poll: shutdown's wake of a task that is already scheduled does nothing, and the future keeps its waker elsewhere.
    #[test]
    fn a_listed_task_taken_before_shutdown_and_polled_after_it_is_dropped() {
        let executor = Executor::new(2);
        let dropped = Arc::new(AtomicBool::new(false));
        let flag = Flag(Arc::clone(&dropped));
        let kept: Arc<std::sync::Mutex<Option<Waker>>> = Arc::default();
        let keeper = Arc::clone(&kept);
        executor
            .spawn(async move {
                let _flag = flag;
                poll_fn(|cx| {
                    *keeper.lock().unwrap() = Some(cx.waker().clone());
                    Poll::<()>::Pending
                })
                .await;
            })
            .detach();
        assert!(executor.try_tick(), "the first poll lists the task");
        assert_eq!(executor.registered(), 1);
        kept.lock()
            .unwrap()
            .take()
            .expect("the task kept its waker")
            .wake();
        let runnable = executor.core.queue.pop().expect("the wake queued the task");
        executor.shutdown();
        let home = executor.core.a_shard();
        let _home = HomeGuard::enter(executor.core.id, 0, &home);
        runnable.run();
        assert!(
            dropped.load(Ordering::SeqCst),
            "the task outlived its executor"
        );
        assert_eq!(executor.registered(), 0);
    }
}
