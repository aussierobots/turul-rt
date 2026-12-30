//! The native backend for turul-rt-core, with no tokio dependency.
//!
//! [`Runtime`] runs tasks on worker threads (or on the thread that calls [`Runtime::block_on`]) and lends its
//! executor to `turul-rt-core`, so a spawn allocates once. Timers come from `async-io`. No unsafe code is needed; the
//! crate forbids it like the others.
//!
//! Which scheduler runs the tasks, how a worker waits and how it takes turns are chosen when a runtime starts, in code
//! ([`Options`]) or through environment variables. Every choice has a default, so none has to be made.

#![forbid(unsafe_code)]

use std::future::Future;
use std::future::poll_fn;
use std::io;
use std::pin::pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(feature = "experimental-reference-scheduler")]
use std::sync::{Mutex, PoisonError};
use std::task::{Context, Poll, Wake, Waker};
use std::thread::{self, JoinHandle};
use std::time::Duration;

#[cfg(feature = "experimental-reference-scheduler")]
use async_executor::Executor as ReferenceExecutor;
use turul_rt_core::Lent;
use turul_rt_core::testing::{TestOptions, TestRuntime};
use turul_rt_core::{
    Backend, BlockingLimits, BlockingPool, BoxFuture, ErasedTask, Instant, RuntimeHandle,
    SystemTime, TaskClass,
};
use turul_rt_executor::Executor;

use crate::driving::Tuning;

pub use crate::driving::Summon;

pub use turul_rt_executor::{NextTask, Turn};

mod driving;
pub mod net;
mod reactor;
mod readiness;
#[cfg(all(test, not(readiness_model)))]
mod tests;

/// The reference executor behind its backend. Shutdown takes it away, which cancels every task still pending.
#[cfg(feature = "experimental-reference-scheduler")]
type Slot = Mutex<Option<Arc<ReferenceExecutor<'static>>>>;

/// A named, complete set of settings for what an application is for, named for how the work behaves. All are
/// experimental: none is recommended over naming nothing, and while the crate is unpublished what a name holds may
/// change. A profile sets how the workers schedule; compute workers, `Control` workers and limits are set beside it.
/// Code chooses one with [`Options::profile`]; the environment variable `TURUL_RT_NATIVE_PROFILE` names one as
/// [`Profile::name`] spells it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Profile {
    /// No particular shape: the default settings, by name.
    Balanced,
    /// Requests beside handlers that compute for milliseconds: a slot for each worker's next task and turns of 50
    /// microseconds.
    MixedCompute,
    /// Requests and long-lived streams with little computation: a slot for each worker's next task, turns of 7 tasks
    /// and at most 32 events from a busy look at the sockets.
    IoResponsive,
}

/// What a profile puts in place of the defaults. It says each value, those equal to today's defaults too, so that a
/// change of default leaves the profile as it is.
#[derive(Clone, Copy)]
struct Preset {
    scheduler: Scheduler,
    driver: Driver,
    turn: Turn,
    admit_shared: bool,
    summon: Summon,
    watch_period: Duration,
    fresh_first: Option<usize>,
    busy_events: Option<usize>,
    busy_wake: bool,
    steal_half: bool,
}

impl Profile {
    pub const ALL: [Self; 3] = [Self::Balanced, Self::MixedCompute, Self::IoResponsive];

    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Balanced => "balanced",
            Self::MixedCompute => "mixed-compute",
            Self::IoResponsive => "io-responsive",
        }
    }

    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|profile| profile.name() == name)
    }

    /// Nothing for [`Self::Balanced`], whose every setting is the default.
    fn preset(self) -> Option<Preset> {
        let common = Preset {
            scheduler: Scheduler::WorkerLocalHandoff,
            driver: Driver::MioFew,
            turn: Turn::Adaptive(Duration::from_millis(1)),
            admit_shared: true,
            summon: Summon::Several,
            watch_period: Duration::from_millis(1),
            fresh_first: None,
            busy_events: None,
            busy_wake: true,
            steal_half: false,
        };
        match self {
            Self::Balanced => None,
            Self::MixedCompute => Some(Preset {
                scheduler: Scheduler::WorkerLocalSlots,
                turn: Turn::Adaptive(Duration::from_micros(50)),
                ..common
            }),
            Self::IoResponsive => Some(Preset {
                scheduler: Scheduler::WorkerLocalSlots,
                turn: Turn::Tasks(7),
                busy_events: Some(32),
                ..common
            }),
        }
    }
}

/// A scheduler a runtime can run on. All are experimental: they are kept to be compared, and the default may change.
/// Code chooses one with [`Options::scheduler`]; the environment variable `TURUL_RT_NATIVE_CANDIDATE` names one as
/// [`Scheduler::name`] spells it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum Scheduler {
    /// `async-executor`, with each task carrying a handle to its runtime: the comparison baseline. It has two known
    /// faults: a task woken while the runtime shuts down can be left unfinished, and a `block_on` entered again on a
    /// current-thread runtime can wait for ever.
    Reference,
    /// The first-party executor, with each task carrying a handle to its runtime.
    Borrowed,
    /// The first-party executor, with each worker making the runtime current once and tasks carrying nothing.
    WorkerLocal,
    /// `Borrowed`, with a slot for each worker that any worker can take from.
    BorrowedSlots,
    /// `WorkerLocal`, with a slot for each worker that any worker can take from.
    WorkerLocalSlots,
    /// `WorkerLocal`, waking another worker only from one that had slept and only while a task waits. The default.
    #[default]
    WorkerLocalHandoff,
    /// `WorkerLocal`, waking nobody for a lone task while an idle worker watches for held workers on a timer.
    WorkerLocalWatched,
    /// `WorkerLocal`, asking to wake a worker only for work that would otherwise wait.
    WorkerLocalSelective,
    /// Each task belongs to one worker, which alone runs it.
    Owned,
    /// `Owned`, with idle workers borrowing from a worker that has a backlog.
    OwnedLending,
}

impl Scheduler {
    pub const ALL: [Self; 10] = [
        Self::Reference,
        Self::Borrowed,
        Self::WorkerLocal,
        Self::BorrowedSlots,
        Self::WorkerLocalSlots,
        Self::WorkerLocalHandoff,
        Self::WorkerLocalWatched,
        Self::WorkerLocalSelective,
        Self::Owned,
        Self::OwnedLending,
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
            Self::WorkerLocalHandoff => "worker-local-handoff",
            Self::WorkerLocalWatched => "worker-local-watched",
            Self::WorkerLocalSelective => "worker-local-selective",
            Self::Owned => "owned",
            Self::OwnedLending => "owned-lending",
        }
    }

    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|candidate| candidate.name() == name)
    }

    /// The scheduler `TURUL_RT_NATIVE_CANDIDATE` names, or the default when it is not set.
    pub fn from_env() -> io::Result<Self> {
        Ok(named(&variable, SCHEDULER, Self::parse)?.unwrap_or_default())
    }

    /// Whether each task belongs to one worker.
    fn owns_tasks(self) -> bool {
        matches!(self, Self::Owned | Self::OwnedLending)
    }

    /// Whether what sets it apart is how worker threads share tasks.
    fn is_about_workers(self) -> bool {
        !matches!(self, Self::Reference | Self::Borrowed | Self::WorkerLocal)
    }

    fn engine_with(self, workers: usize, turns: Turns) -> Engine {
        match self {
            #[cfg(feature = "experimental-reference-scheduler")]
            Self::Reference => Engine::reference(),
            #[cfg(not(feature = "experimental-reference-scheduler"))]
            Self::Reference => unreachable!("refused when the options were settled"),
            Self::Borrowed => Engine::own(workers, false, Executor::with_local_queues, turns),
            Self::WorkerLocal => Engine::own(workers, true, Executor::with_local_queues, turns),
            Self::BorrowedSlots => {
                Engine::own(workers, false, Executor::with_stealable_slots, turns)
            }
            Self::WorkerLocalSlots => {
                Engine::own(workers, true, Executor::with_stealable_slots, turns)
            }
            Self::WorkerLocalHandoff => {
                Engine::own(workers, true, Executor::with_queued_handoff, turns)
            }
            Self::WorkerLocalWatched => Engine::own(workers, true, watched_executor, turns),
            Self::WorkerLocalSelective => {
                Engine::own(workers, true, Executor::with_selective_wakes, turns)
            }
            Self::Owned => Engine::own(workers, true, Executor::with_owned_queues, turns),
            Self::OwnedLending => Engine::own(workers, true, Executor::with_lending_queues, turns),
        }
    }
}

/// How long a watching worker sleeps between looks: a held worker delays a task queued behind it by up to twice this and however late the
/// timer fires.
const WATCH_PERIOD: Duration = Duration::from_millis(1);

fn watched_executor(workers: usize) -> Executor {
    Executor::with_watched_queues(workers, WATCH_PERIOD, |period| async move {
        async_io::Timer::after(period).await;
    })
}

/// How the workers of a first-party scheduler take turns. It is chosen apart from the scheduler.
#[cfg_attr(test, derive(Debug, PartialEq))]
#[derive(Clone, Copy, Default)]
struct Turns {
    /// How long a turn is; with none, the executor's own 200 tasks.
    turn: Option<Turn>,
    /// Whether a yielding task lets one task of the shared queue go ahead of it.
    admit_shared: bool,
    /// How many woken tasks may go ahead of one that yielded; with none, a worker takes its tasks in turn.
    fresh_first: Option<usize>,
    /// Whether a worker that steals takes up to half of a queue.
    steal_half: bool,
    /// The next-task slot the scheduler is given; with none, it keeps its own, if it has one.
    slot: Option<NextTask>,
    /// Whether the newest task takes a full slot.
    newest: bool,
}

impl Turns {
    fn apply(self, executor: Executor) -> Executor {
        let executor = match self.turn {
            Some(turn) => executor.with_turns(turn, turn_clock),
            None => executor,
        };
        let executor = match self.fresh_first {
            Some(waits) => executor.with_yielded_waiting(waits),
            None => executor,
        };
        let executor = match self.slot {
            Some(slot) => executor.with_next_task_slot(slot),
            None => executor,
        };
        let executor = if self.newest {
            executor.with_newest_in_slot()
        } else {
            executor
        };
        let executor = if self.steal_half {
            executor.with_half_stealing()
        } else {
            executor
        };
        if self.admit_shared {
            executor.with_yields_admitting_shared()
        } else {
            executor
        }
    }
}

const SCHEDULER: &str = "TURUL_RT_NATIVE_CANDIDATE";
const DRIVER: &str = "TURUL_RT_NATIVE_DRIVER";
const TURN: &str = "TURUL_RT_NATIVE_TURN";
const YIELDED: &str = "TURUL_RT_NATIVE_YIELDED";
const WATCH: &str = "TURUL_RT_NATIVE_WATCH";
const BUSY_EVENTS: &str = "TURUL_RT_NATIVE_BUSY_EVENTS";
const BUSY_WAKE: &str = "TURUL_RT_NATIVE_BUSY_WAKE";
const DNS: &str = "TURUL_RT_NATIVE_MAX_DNS_LOOKUPS";
const DNS_WAITING: &str = "TURUL_RT_NATIVE_MAX_WAITING_DNS_LOOKUPS";
const COMPUTE: &str = "TURUL_RT_NATIVE_COMPUTE_WORKERS";
const LENDING: &str = "TURUL_RT_NATIVE_COMPUTE_LENDING";
const CONTROL: &str = "TURUL_RT_NATIVE_CONTROL_WORKERS";
const STEAL: &str = "TURUL_RT_NATIVE_STEAL";
const SUMMON: &str = "TURUL_RT_NATIVE_SUMMON";
const NEXT_TASK_SLOT: &str = "TURUL_RT_NATIVE_NEXT_TASK_SLOT";
const NEXT_TASK_NEWEST: &str = "TURUL_RT_NATIVE_NEXT_TASK_NEWEST";
const FRESH: &str = "TURUL_RT_NATIVE_FRESH_FIRST";
const PROFILE: &str = "TURUL_RT_NATIVE_PROFILE";

/// The turn a first-party scheduler takes when none is asked for: short, so that sockets and timers are looked at
/// soon beside tasks that yield.
const DEFAULT_TURN: Turn = Turn::Adaptive(Duration::from_millis(1));

/// The settings of a native runtime, made in code. All are experimental. For each, the first of these that says
/// anything decides: code that sets it, the [`Profile`] named in code, its environment variable, the profile that
/// `TURUL_RT_NATIVE_PROFILE` names, the default. A profile named in code is complete, so no variable then changes the
/// runtime.
///
/// | Setting | Method | Variable | Default |
/// |---|---|---|---|
/// | profile | [`profile`](Self::profile) | `TURUL_RT_NATIVE_PROFILE`: `balanced`, `mixed-compute` or `io-responsive` | none |
/// | scheduler | [`scheduler`](Self::scheduler) | `TURUL_RT_NATIVE_CANDIDATE` | [`Scheduler::WorkerLocalHandoff`] |
/// | driver | [`driver`](Self::driver) | `TURUL_RT_NATIVE_DRIVER` | [`Driver::MioFew`] with worker threads on Unix and a first-party scheduler, otherwise [`Driver::Reactor`] |
/// | turn | [`turn`](Self::turn) | `TURUL_RT_NATIVE_TURN`: `tasks:64`, `elapsed:1000` or `adaptive:1000`, in microseconds | adaptive, a millisecond; the reference has none |
/// | admission from the shared queue | [`admit_shared`](Self::admit_shared) | `TURUL_RT_NATIVE_YIELDED`: `admit-shared` or `own` | on wherever it applies |
/// | watcher period | [`watch_period`](Self::watch_period) | `TURUL_RT_NATIVE_WATCH`, in microseconds | a millisecond; [`Driver::MioFew`] and [`Driver::MioFewShare`] only |
/// | woken tasks ahead of yielded ones | [`fresh_first`](Self::fresh_first) | `TURUL_RT_NATIVE_FRESH_FIRST`: how many | none; [`Scheduler::WorkerLocalHandoff`] only |
/// | second wake-up | [`summon`](Self::summon) | `TURUL_RT_NATIVE_SUMMON`: `never`, `several` or `any` | [`Summon::Several`]; [`Driver::MioFew`] and [`Driver::MioFewShare`] only |
/// | events a busy look takes | [`busy_events`](Self::busy_events) | `TURUL_RT_NATIVE_BUSY_EVENTS` | as a wait does; the `mio` drivers only |
/// | wake-up after a full busy look | [`busy_wake`](Self::busy_wake) | `TURUL_RT_NATIVE_BUSY_WAKE`: `yes` or `no` | on; where the look is bounded and the driver is watched |
/// | stealing half a queue | [`steal_half`](Self::steal_half) | `TURUL_RT_NATIVE_STEAL`: `one` or `half` | half; schedulers whose workers steal only |
/// | next-task slot | [`next_task_slot`](Self::next_task_slot) | `TURUL_RT_NATIVE_NEXT_TASK_SLOT`: `shared` or `private` | the scheduler's own, if it has one; `worker-local` and `worker-local-handoff` only, `private` the second only |
/// | newest task takes the slot | [`next_task_newest`](Self::next_task_newest) | `TURUL_RT_NATIVE_NEXT_TASK_NEWEST`: `yes` or `no` | off; where there is a slot |
/// | name lookups under way at once | [`max_dns_lookups`](Self::max_dns_lookups) | `TURUL_RT_NATIVE_MAX_DNS_LOOKUPS` | 64 |
/// | workers for [`TaskClass::Cpu`] tasks | [`compute_workers`](Self::compute_workers) | `TURUL_RT_NATIVE_COMPUTE_WORKERS` | none |
/// | idle workers lent to computing | [`compute_lending`](Self::compute_lending) | `TURUL_RT_NATIVE_COMPUTE_LENDING` | none |
/// | workers for [`TaskClass::Control`] tasks | [`control_workers`](Self::control_workers) | `TURUL_RT_NATIVE_CONTROL_WORKERS` | none |
/// | name lookups waiting for one of those | [`max_waiting_dns_lookups`](Self::max_waiting_dns_lookups) | `TURUL_RT_NATIVE_MAX_WAITING_DNS_LOOKUPS` | no limit |
///
/// A setting made in code that cannot apply to the runtime asked for is an error, and so are variables that cannot
/// apply together. A variable is for every runtime of the process: it is passed over where code chose a scheduler or
/// driver it does not fit, and, if it concerns worker threads, by a runtime that has none.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Options {
    profile: Option<Profile>,
    scheduler: Option<Scheduler>,
    driver: Option<Driver>,
    turn: Option<Turn>,
    admit_shared: Option<bool>,
    fresh_first: Option<usize>,
    steal_half: Option<bool>,
    next_task_slot: Option<NextTask>,
    next_task_newest: Option<bool>,
    watch_period: Option<Duration>,
    busy_events: Option<usize>,
    busy_wake: Option<bool>,
    summon: Option<Summon>,
    dns_lookups: Option<usize>,
    dns_waiting: Option<usize>,
    compute_workers: Option<usize>,
    compute_lending: Option<usize>,
    control_workers: Option<usize>,
    blocking: Option<BlockingLimits>,
}

impl From<Scheduler> for Options {
    fn from(scheduler: Scheduler) -> Self {
        Self::new().scheduler(scheduler)
    }
}

impl Options {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The kind of workload to be set for. It is for worker threads.
    #[must_use]
    pub fn profile(mut self, profile: Profile) -> Self {
        self.profile = Some(profile);
        self
    }

    /// The profile named in code, if one was.
    #[must_use]
    pub fn named_profile(&self) -> Option<Profile> {
        self.profile
    }

    /// The scheduler that runs the tasks.
    #[must_use]
    pub fn scheduler(mut self, scheduler: Scheduler) -> Self {
        self.scheduler = Some(scheduler);
        self
    }

    /// How a worker waits, and which reactor the sockets are on. Only [`Driver::Reactor`] applies without worker
    /// threads.
    #[must_use]
    pub fn driver(mut self, driver: Driver) -> Self {
        self.driver = Some(driver);
        self
    }

    /// How long a worker runs tasks before it looks at its driver. A task is never interrupted. The reference
    /// scheduler has no such setting.
    #[must_use]
    pub fn turn(mut self, turn: Turn) -> Self {
        self.turn = Some(turn);
        self
    }

    /// The most socket events a busy worker takes when it looks at its reactor without waiting; the rest stay for a
    /// later look or wait, and a full look summons a worker that stands by unless [`Summon::Never`] is set. A setting
    /// of the `mio` drivers: `TURUL_RT_NATIVE_BUSY_EVENTS`.
    #[must_use]
    pub fn busy_events(mut self, most: usize) -> Self {
        self.busy_events = Some(most);
        self
    }

    /// Whether a look that takes as many events as [`busy_events`](Self::busy_events) allows also wakes a worker that
    /// stands by, as it does unless this says otherwise: `TURUL_RT_NATIVE_BUSY_WAKE`, `yes` or `no`.
    #[must_use]
    pub fn busy_wake(mut self, wake: bool) -> Self {
        self.busy_wake = Some(wake);
        self
    }

    /// Workers for [`TaskClass::Cpu`] tasks, beside the workers that serve I/O: none unless set, and then such tasks run
    /// with the others. They run no other task. First-party schedulers with worker
    /// threads only: `TURUL_RT_NATIVE_COMPUTE_WORKERS`.
    #[must_use]
    pub fn compute_workers(mut self, workers: usize) -> Self {
        self.compute_workers = Some(workers);
        self
    }

    /// Workers for [`TaskClass::Control`] tasks, which run nothing else: none unless set, and then such tasks run with
    /// the others. A `Control` task then runs although every other worker is held. Sockets are still read by the
    /// workers that serve I/O. First-party schedulers with worker threads only: `TURUL_RT_NATIVE_CONTROL_WORKERS`.
    #[must_use]
    pub fn control_workers(mut self, workers: usize) -> Self {
        self.control_workers = Some(workers);
        self
    }

    /// How many idle workers that serve I/O may run waiting [`TaskClass::Cpu`] tasks at once, while every compute worker
    /// is busy: none unless set. It is below the number of those workers, so at least one stays free of computing. A
    /// task taken this way holds its worker until it gives it back. Needs compute workers:
    /// `TURUL_RT_NATIVE_COMPUTE_LENDING`.
    #[must_use]
    pub fn compute_lending(mut self, workers: usize) -> Self {
        self.compute_lending = Some(workers);
        self
    }

    /// The most name lookups under way at once, each on a thread of its own: 64 unless set. A lookup over it waits for a
    /// place, and keeps one until the resolver returns, even if its caller has given up.
    #[must_use]
    pub fn max_dns_lookups(mut self, most: usize) -> Self {
        self.dns_lookups = Some(most);
        self
    }

    /// The limits of [`RuntimeHandle::spawn_blocking`]: its threads, the jobs that may wait, how long an idle thread is
    /// kept and how long shutdown waits. [`BlockingLimits::default`] unless set.
    #[must_use]
    pub fn blocking(mut self, limits: BlockingLimits) -> Self {
        self.blocking = Some(limits);
        self
    }

    /// The blocking limits set here, if any.
    #[must_use]
    pub fn named_blocking(&self) -> Option<BlockingLimits> {
        self.blocking
    }

    /// The most name lookups waiting for a place at once: no limit unless set. A connect that would be one more fails at
    /// once with [`std::io::ErrorKind::ResourceBusy`]. Zero lets none wait.
    #[must_use]
    pub fn max_waiting_dns_lookups(mut self, most: usize) -> Self {
        self.dns_waiting = Some(most);
        self
    }

    /// Whether a worker that steals takes up to half of another's queue, at most 32 tasks, where it otherwise takes one.
    /// Only schedulers whose workers steal have it: `TURUL_RT_NATIVE_STEAL`, `one` or `half`.
    #[must_use]
    pub fn steal_half(mut self, half: bool) -> Self {
        self.steal_half = Some(half);
        self
    }

    /// Gives each worker a slot for the task a running task spawns or wakes, run before the worker's queue. An idle
    /// worker may take from a shared slot. A private slot is its own worker's alone and wakes nobody, so what is in it
    /// waits for the running poll while other workers sleep, and a poll that blocks its thread waiting for that task
    /// never returns. For `worker-local` and `worker-local-handoff` with worker threads; private for the second only:
    /// `TURUL_RT_NATIVE_NEXT_TASK_SLOT`, `shared` or `private`.
    #[must_use]
    pub fn next_task_slot(mut self, slot: NextTask) -> Self {
        self.next_task_slot = Some(slot);
        self
    }

    /// The slot set in code, if it was.
    #[must_use]
    pub fn named_next_task_slot(&self) -> Option<NextTask> {
        self.next_task_slot
    }

    /// Whether the newest task takes a full next-task slot, and the one that was there goes on the queue. For a
    /// scheduler with a slot: `TURUL_RT_NATIVE_NEXT_TASK_NEWEST`, `yes` or `no`.
    #[must_use]
    pub fn next_task_newest(mut self, newest: bool) -> Self {
        self.next_task_newest = Some(newest);
        self
    }

    /// Whether the newest task was said, in code, to take the slot.
    #[must_use]
    pub fn named_next_task_newest(&self) -> Option<bool> {
        self.next_task_newest
    }

    /// Whether a task that yields lets one task of the shared queue go ahead of it. It applies to a first-party
    /// scheduler with worker threads whose tasks do not belong to workers.
    #[must_use]
    pub fn admit_shared(mut self, admit: bool) -> Self {
        self.admit_shared = Some(admit);
        self
    }

    /// How often the watcher of [`Driver::MioFew`] or [`Driver::MioFewShare`] looks for a driver.
    #[must_use]
    pub fn watch_period(mut self, period: Duration) -> Self {
        self.watch_period = Some(period);
        self
    }

    /// Which turns have a driver of [`Driver::MioFew`] or [`Driver::MioFewShare`] that leaves with work of its own summon another worker to drive
    /// at once; the watcher sees to the others.
    #[must_use]
    pub fn summon(mut self, summon: Summon) -> Self {
        self.summon = Some(summon);
        self
    }

    /// Has a worker run tasks woken from elsewhere, such as by a socket or a timer, ahead of its tasks that yielded; the
    /// oldest of those runs once `waits` others have gone ahead of it. A task woken while it ran counts as yielded. It applies to [`Scheduler::WorkerLocalHandoff`] with worker threads.
    #[must_use]
    pub fn fresh_first(mut self, waits: usize) -> Self {
        self.fresh_first = Some(waits);
        self
    }

    /// The bound on woken tasks ahead of a yielded one set in code, if it was.
    #[must_use]
    pub fn named_fresh_first(&self) -> Option<usize> {
        self.fresh_first
    }

    /// The scheduler named in code, if one was.
    #[must_use]
    pub fn named_scheduler(&self) -> Option<Scheduler> {
        self.scheduler
    }

    /// The driver named in code, if one was.
    #[must_use]
    pub fn named_driver(&self) -> Option<Driver> {
        self.driver
    }

    /// The turn set in code, if one was.
    #[must_use]
    pub fn named_turn(&self) -> Option<Turn> {
        self.turn
    }

    /// The watcher period set in code, if it was.
    #[must_use]
    pub fn named_watch_period(&self) -> Option<Duration> {
        self.watch_period
    }

    /// The choice of a second wake-up set in code, if it was.
    #[must_use]
    pub fn named_summon(&self) -> Option<Summon> {
        self.summon
    }

    /// The bound on the events of a busy look set in code, if it was.
    #[must_use]
    pub fn named_busy_events(&self) -> Option<usize> {
        self.busy_events
    }

    /// The choice of a wake-up after a full busy look set in code, if it was.
    #[must_use]
    pub fn named_busy_wake(&self) -> Option<bool> {
        self.busy_wake
    }

    /// The choice of stealing half a queue set in code, if it was.
    #[must_use]
    pub fn named_steal_half(&self) -> Option<bool> {
        self.steal_half
    }

    /// The number of compute workers set in code, if it was.
    #[must_use]
    pub fn named_compute_workers(&self) -> Option<usize> {
        self.compute_workers
    }

    /// The number of workers lent to computing set in code, if it was.
    #[must_use]
    pub fn named_compute_lending(&self) -> Option<usize> {
        self.compute_lending
    }

    #[doc(hidden)]
    #[must_use]
    pub fn named_control_workers(&self) -> Option<usize> {
        self.control_workers
    }

    /// The limit on name lookups under way set in code, if it was.
    #[must_use]
    pub fn named_max_dns_lookups(&self) -> Option<usize> {
        self.dns_lookups
    }

    /// The limit on name lookups waiting set in code, if it was.
    #[must_use]
    pub fn named_max_waiting_dns_lookups(&self) -> Option<usize> {
        self.dns_waiting
    }

    /// The admission from the shared queue set in code, if it was.
    #[must_use]
    pub fn named_admit_shared(&self) -> Option<bool> {
        self.admit_shared
    }

    /// Every setting decided for a runtime of `workers` threads, with `variable` standing for the environment.
    fn settle(
        self,
        workers: usize,
        variable: &impl Fn(&str) -> io::Result<Option<String>>,
    ) -> io::Result<Settled> {
        self.settle_with(workers, variable, Profile::preset)
    }

    /// [`Self::settle`], with `preset_of` saying what a profile holds.
    fn settle_with(
        self,
        workers: usize,
        variable: &impl Fn(&str) -> io::Result<Option<String>>,
        preset_of: fn(Profile) -> Option<Preset>,
    ) -> io::Result<Settled> {
        let has_workers = workers > 0;
        if let Some(profile) = self.profile
            && !has_workers
        {
            return Err(inapplicable(format!(
                "the profile {} is for worker threads, and there are none",
                profile.name()
            )));
        }
        // A profile named in code is complete: no variable changes it.
        let in_code = self.profile;
        let environment = variable;
        let variable = &|name: &str| match in_code {
            Some(_) => Ok(None),
            None => environment(name),
        };
        let profile = match in_code {
            Some(profile) => Some(profile),
            None => named(variable, PROFILE, Profile::parse)?.filter(|_| has_workers),
        };
        let preset = profile.and_then(preset_of);
        let scheduler = match self.scheduler {
            Some(scheduler) => scheduler,
            None => named(variable, SCHEDULER, Scheduler::parse)?
                .or(preset.map(|preset| preset.scheduler))
                .unwrap_or_default(),
        };
        if !has_workers && self.scheduler.is_some_and(Scheduler::is_about_workers) {
            return Err(inapplicable(format!(
                "the scheduler {} is about how worker threads share tasks, and there are none",
                scheduler.name()
            )));
        }
        let first_party = scheduler != Scheduler::Reference;
        let admits = first_party && !scheduler.owns_tasks() && has_workers;

        let turn = match self.turn {
            Some(turn) if turn.allows_nothing() => {
                return Err(inapplicable(format!(
                    "a turn must allow something: {turn:?}"
                )));
            }
            Some(turn) if !first_party => {
                return Err(inapplicable(format!(
                    "the reference scheduler has no turn to set: {turn:?}"
                )));
            }
            Some(turn) => Some(turn),
            None => match named(variable, TURN, Turn::parse)? {
                Some(turn) if first_party => Some(turn),
                Some(_) if self.scheduler.is_none() => {
                    return Err(inapplicable(format!(
                        "{TURN} is set, and the reference scheduler has no turn"
                    )));
                }
                _ => first_party.then_some(preset.map_or(DEFAULT_TURN, |preset| preset.turn)),
            },
        };

        let admit_shared = match self.admit_shared {
            Some(true) if !admits => {
                return Err(inapplicable(format!(
                    "admission from the shared queue does not apply to the scheduler {} with {workers} workers",
                    scheduler.name()
                )));
            }
            Some(admit) => admit,
            None => match named(variable, YIELDED, parse_yielded)? {
                Some(true)
                    if self.scheduler.is_none() && (!first_party || scheduler.owns_tasks()) =>
                {
                    return Err(inapplicable(format!(
                        "{YIELDED} is set, and admission does not apply to the scheduler {}",
                        scheduler.name()
                    )));
                }
                Some(admit) => admit && admits,
                None => admits && preset.is_none_or(|preset| preset.admit_shared),
            },
        };

        let driver = match self.driver {
            Some(driver) if driver != Driver::Reactor && !has_workers => {
                return Err(inapplicable(format!(
                    "the driver {} serves worker threads, and there are none",
                    driver.name()
                )));
            }
            Some(Driver::ReactorHome) if !first_party => {
                return Err(inapplicable(
                    "the driver reactor-home needs a first-party scheduler".to_owned(),
                ));
            }
            Some(driver) => driver,
            None => match named(variable, DRIVER, Driver::parse)? {
                _ if !has_workers => Driver::Reactor,
                Some(Driver::ReactorHome) if !first_party && self.scheduler.is_none() => {
                    return Err(inapplicable(format!(
                        "{DRIVER} is reactor-home, which needs a first-party scheduler"
                    )));
                }
                Some(Driver::ReactorHome) if !first_party => Driver::Reactor,
                Some(driver) => driver,
                None if first_party && cfg!(unix) => {
                    preset.map_or(Driver::MioFew, |preset| preset.driver)
                }
                None => Driver::Reactor,
            },
        };

        let watched = driver.watched();
        if !watched && (self.watch_period.is_some() || self.summon.is_some()) {
            return Err(inapplicable(format!(
                "the watcher period and the second wake-up are settings of mio-few and mio-few-share, and the driver is {}",
                driver.name()
            )));
        }
        let period = match self.watch_period {
            Some(period) => Some(period),
            None => named(variable, WATCH, parse_watch)?,
        };
        let summon = match self.summon {
            Some(summon) => Some(summon),
            None => named(variable, SUMMON, Summon::parse)?,
        };
        if period.is_some_and(|period| period.is_zero()) {
            return Err(inapplicable("a watcher period must not be zero".to_owned()));
        }
        // Variables alone that set this driver's settings and name another driver, or a scheduler that runs on another,
        // contradict each other.
        if !watched
            && has_workers
            && self.driver.is_none()
            && (period.is_some() || summon.is_some())
            && (named(variable, DRIVER, Driver::parse)?.is_some()
                || (self.scheduler.is_none() && !first_party))
        {
            return Err(inapplicable(format!(
                "{WATCH} and {SUMMON} are settings of mio-few and mio-few-share, and the driver of the scheduler {} is {}",
                scheduler.name(),
                driver.name()
            )));
        }
        let mut tuning = Tuning::default();
        if let Some(period) = period.or(preset.map(|preset| preset.watch_period)) {
            tuning.watch_period = period;
        }
        if let Some(summon) = summon.or(preset.map(|preset| preset.summon)) {
            tuning.summon = summon;
        }
        let polls_mio = driver.polls_mio();
        if self.busy_events.is_some() && !polls_mio {
            return Err(inapplicable(format!(
                "a bound on the events of a look is a setting of the mio drivers, and the driver is {}",
                driver.name()
            )));
        }
        let busy_events = match self.busy_events {
            Some(most) => Some(most),
            None => named(variable, BUSY_EVENTS, |value| value.parse().ok())?
                .or(preset.and_then(|preset| preset.busy_events))
                .filter(|_| polls_mio),
        };
        if busy_events == Some(0) {
            return Err(inapplicable(
                "a look that takes no events would serve no socket".to_owned(),
            ));
        }
        tuning.busy_events = busy_events;
        if self.busy_wake.is_some() && !watched {
            return Err(inapplicable(format!(
                "the wake-up after a full bounded look is a setting of mio-few and mio-few-share, and the driver is {}",
                driver.name()
            )));
        }
        let busy_wake = match self.busy_wake {
            Some(wake) => Some(wake),
            None => named(variable, BUSY_WAKE, |value| match value {
                "yes" => Some(true),
                "no" => Some(false),
                _ => None,
            })?
            .filter(|_| watched),
        };
        if let Some(wake) = busy_wake {
            if busy_events.is_none() {
                return Err(inapplicable(format!(
                    "the wake-up after a look is a setting of a bounded look, and none is set \
                     (busy_events, or {BUSY_EVENTS})"
                )));
            }
            tuning.busy_wake = wake;
        } else if let Some(preset) = preset {
            tuning.busy_wake = preset.busy_wake;
        }
        let dns_lookups = match self.dns_lookups {
            Some(most) => most,
            None => named(variable, DNS, |value| value.parse().ok())?.unwrap_or(net::DNS_LOOKUPS),
        };
        if dns_lookups == 0 {
            return Err(inapplicable(
                "with no name lookups at a time, no name would ever be resolved".to_owned(),
            ));
        }

        let compute_workers = match self.compute_workers {
            Some(_) if !has_workers || !first_party => {
                return Err(inapplicable(
                    "compute workers stand beside the worker threads of a first-party scheduler"
                        .to_owned(),
                ));
            }
            Some(count) => Some(count),
            // A variable is for every runtime of a process, so it is passed over where it does not fit.
            None => named(variable, COMPUTE, |value| value.parse().ok())?
                .filter(|_| has_workers && first_party),
        };
        if compute_workers == Some(0) {
            return Err(inapplicable(
                "with no compute workers, leave the setting out".to_owned(),
            ));
        }

        let compute_lending = match self.compute_lending {
            Some(_) if compute_workers.is_none() => {
                return Err(inapplicable(
                    "lending workers to computing needs compute workers".to_owned(),
                ));
            }
            Some(most) => Some(most),
            None => named(variable, LENDING, |value| value.parse().ok())?
                .filter(|_| compute_workers.is_some()),
        };
        if compute_lending.is_some_and(|most| most == 0 || most >= workers) {
            return Err(inapplicable(format!(
                "of {workers} workers, at least one and at most all but one can be lent to computing"
            )));
        }

        let control_workers = match self.control_workers {
            Some(_) if !has_workers || !first_party => {
                return Err(inapplicable(
                    "control workers stand beside the worker threads of a first-party scheduler"
                        .to_owned(),
                ));
            }
            Some(count) => Some(count),
            None => named(variable, CONTROL, |value| value.parse().ok())?
                .filter(|_| has_workers && first_party),
        };
        if control_workers == Some(0) {
            return Err(inapplicable(
                "with no control workers, leave the setting out".to_owned(),
            ));
        }

        let handoff = scheduler == Scheduler::WorkerLocalHandoff && has_workers;
        if self.fresh_first == Some(0) {
            return Err(inapplicable(
                "a yielded task waits behind at least one other".to_owned(),
            ));
        }
        if self.fresh_first.is_some() && !handoff {
            return Err(inapplicable(format!(
                "fresh_first is a setting of worker-local-handoff with worker threads, not of {}",
                scheduler.name()
            )));
        }
        let fresh_first = match self.fresh_first {
            Some(waits) => Some(waits),
            None => match named(variable, FRESH, |value| {
                value.parse().ok().filter(|waits| *waits > 0)
            })? {
                Some(waits) if handoff => Some(waits),
                // For every runtime of the process: passed over where code chose a scheduler it does not fit.
                Some(_) if self.scheduler.is_some() || !has_workers => None,
                Some(_) => {
                    return Err(inapplicable(format!(
                        "{FRESH} is a setting of worker-local-handoff, and the scheduler is {}",
                        scheduler.name()
                    )));
                }
                None => preset
                    .and_then(|preset| preset.fresh_first)
                    .filter(|_| handoff),
            },
        };

        let steals = has_workers
            && !matches!(
                scheduler,
                Scheduler::Reference | Scheduler::Owned | Scheduler::OwnedLending
            );
        let steal_half = match self.steal_half {
            Some(true) if !steals => {
                return Err(inapplicable(format!(
                    "stealing half a queue does not apply to the scheduler {}",
                    scheduler.name()
                )));
            }
            Some(half) => half,
            None => match named(variable, STEAL, |value| match value {
                "one" => Some(false),
                "half" => Some(true),
                _ => None,
            })? {
                Some(true) if !steals && self.scheduler.is_none() && has_workers => {
                    return Err(inapplicable(format!(
                        "{STEAL} does not apply to the scheduler {}",
                        scheduler.name()
                    )));
                }
                half => steals && half.unwrap_or(preset.is_none_or(|preset| preset.steal_half)),
            },
        };

        let slottable = has_workers
            && matches!(
                scheduler,
                Scheduler::WorkerLocal | Scheduler::WorkerLocalHandoff
            );
        // A private slot goes with the queued hand-off alone: see the executor.
        let fits = |slot| {
            slottable && (slot == NextTask::Shared || scheduler == Scheduler::WorkerLocalHandoff)
        };
        let no_slot = |slot: NextTask| {
            inapplicable(format!(
                "a {} next-task slot does not apply to the scheduler {}",
                slot.name(),
                scheduler.name()
            ))
        };
        let slot = match self.next_task_slot {
            Some(slot) if !fits(slot) => return Err(no_slot(slot)),
            Some(slot) => Some(slot),
            None => match named(variable, NEXT_TASK_SLOT, NextTask::parse)? {
                Some(slot) if fits(slot) => Some(slot),
                Some(slot) if self.scheduler.is_none() && has_workers => return Err(no_slot(slot)),
                _ => None,
            },
        };
        let slotted = slot.is_some()
            || has_workers
                && matches!(
                    scheduler,
                    Scheduler::BorrowedSlots | Scheduler::WorkerLocalSlots
                );
        let no_newest = || {
            inapplicable(format!(
                "the scheduler {} has no next-task slot for the newest task to take",
                scheduler.name()
            ))
        };
        let newest = match self.next_task_newest {
            Some(true) if !slotted => return Err(no_newest()),
            Some(newest) => newest,
            None => match named(variable, NEXT_TASK_NEWEST, |value| match value {
                "yes" => Some(true),
                "no" => Some(false),
                _ => None,
            })? {
                Some(true) if !slotted && self.scheduler.is_none() && has_workers => {
                    return Err(no_newest());
                }
                newest => slotted && newest == Some(true),
            },
        };

        Ok(Settled {
            scheduler,
            driver,
            turns: Turns {
                turn,
                admit_shared,
                fresh_first,
                steal_half,
                slot,
                newest,
            },
            tuning,
            dns_lookups,
            compute_workers,
            compute_lending,
            control_workers,
            dns_waiting: match self.dns_waiting {
                Some(most) => Some(most),
                None => named(variable, DNS_WAITING, |value| value.parse().ok())?,
            },
        })
    }
}

/// The workers beside those that serve I/O.
#[derive(Default)]
struct Side {
    compute: Option<(usize, Turns)>,
    /// How many serving workers may be lent to the compute workers.
    lending: Option<usize>,
    control: Option<(usize, Turns)>,
}

/// [`Options`] with every choice made.
#[cfg_attr(test, derive(Debug, PartialEq))]
#[derive(Clone, Copy)]
struct Settled {
    scheduler: Scheduler,
    driver: Driver,
    turns: Turns,
    tuning: Tuning,
    dns_lookups: usize,
    dns_waiting: Option<usize>,
    compute_workers: Option<usize>,
    compute_lending: Option<usize>,
    control_workers: Option<usize>,
}

impl Settled {
    /// The settings in force on a runtime of `workers` threads, by name. `-` is one that such a runtime has no use
    /// for, and `none` a limit that is not set.
    fn report(&self, workers: usize, blocking: BlockingLimits) -> Vec<(&'static str, String)> {
        let Turns {
            turn,
            admit_shared,
            fresh_first,
            steal_half,
            slot,
            newest,
        } = self.turns;
        let yes = |flag: bool| if flag { "yes" } else { "no" }.to_owned();
        let limit = |most: Option<usize>| most.map_or("none".to_owned(), |most| most.to_string());
        let when = |used: bool, value: String| if used { value } else { "-".to_owned() };
        let own_slot = workers > 0
            && matches!(
                self.scheduler,
                Scheduler::BorrowedSlots | Scheduler::WorkerLocalSlots
            );
        let slot = slot.or(own_slot.then_some(NextTask::Shared));
        let watched = self.driver.watched();
        let polls_mio = self.driver.polls_mio();
        let tuning = self.tuning;
        vec![
            ("workers", workers.to_string()),
            ("scheduler", self.scheduler.name().to_owned()),
            ("driver", self.driver.name().to_owned()),
            ("turn", turn.map_or("-".to_owned(), Turn::name)),
            ("admit_shared", yes(admit_shared)),
            ("fresh_first", limit(fresh_first)),
            ("steal_half", yes(steal_half)),
            (
                "next_task_slot",
                slot.map_or("none", NextTask::name).to_owned(),
            ),
            ("next_task_newest", yes(newest)),
            (
                "watch_period_us",
                when(watched, tuning.watch_period.as_micros().to_string()),
            ),
            ("summon", when(watched, tuning.summon.name().to_owned())),
            ("busy_events", when(polls_mio, limit(tuning.busy_events))),
            (
                "busy_wake",
                when(
                    watched && tuning.busy_events.is_some(),
                    yes(tuning.busy_wake),
                ),
            ),
            ("dns_lookups", self.dns_lookups.to_string()),
            ("dns_waiting", limit(self.dns_waiting)),
            (
                "compute_workers",
                self.compute_workers.unwrap_or(0).to_string(),
            ),
            (
                "compute_lending",
                self.compute_lending.unwrap_or(0).to_string(),
            ),
            (
                "control_workers",
                self.control_workers.unwrap_or(0).to_string(),
            ),
            ("blocking_threads", blocking.max_threads.to_string()),
            ("blocking_waiting", blocking.max_waiting_jobs.to_string()),
            (
                "blocking_idle_ms",
                blocking.idle_timeout.as_millis().to_string(),
            ),
            (
                "blocking_grace_ms",
                blocking.shutdown_grace.as_millis().to_string(),
            ),
        ]
    }
}

fn parse_watch(value: &str) -> Option<Duration> {
    value.parse().ok().map(Duration::from_micros)
}

fn inapplicable(why: String) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, why)
}

fn variable(name: &str) -> io::Result<Option<String>> {
    match std::env::var(name) {
        Ok(value) => Ok(Some(value)),
        Err(std::env::VarError::NotPresent) => Ok(None),
        Err(error) => Err(io::Error::new(io::ErrorKind::InvalidInput, error)),
    }
}

/// What the variable `name` says, as `parse` reads it.
fn named<T>(
    variable: &impl Fn(&str) -> io::Result<Option<String>>,
    name: &str,
    parse: impl Fn(&str) -> Option<T>,
) -> io::Result<Option<T>> {
    variable(name)?
        .map(|value| {
            parse(&value)
                .ok_or_else(|| inapplicable(format!("{name} is not understood: {value:?}")))
        })
        .transpose()
}

fn parse_yielded(value: &str) -> Option<bool> {
    match value {
        "admit-shared" => Some(true),
        "own" => Some(false),
        _ => None,
    }
}

#[allow(clippy::disallowed_methods)]
fn turn_clock() -> Instant {
    Instant::now()
}

/// How a worker thread waits while it has nothing to run, and which reactor the sockets are on. All are experimental.
/// Code chooses one with [`Options::driver`]; the environment variable `TURUL_RT_NATIVE_DRIVER` names one as
/// [`Driver::name`] spells it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Driver {
    /// `async_io::block_on`: an idle worker may be the thread that waits in the I/O reactor.
    Reactor,
    /// The thread parks, and the reactor is driven by a thread that is not a worker.
    Park,
    /// As `Reactor`, and what the worker's thread wakes while it drives the reactor is queued on that worker.
    ReactorHome,
    /// Idle workers drive, in turn, an edge-triggered reactor of the runtime's own, which its sockets use. Timers stay
    /// with `async-io`.
    Mio,
    /// As `Mio`, with a reactor for each worker. A connection has a home reactor, given out in turn, and what that
    /// reactor wakes is queued on its worker, from where an idle worker may take it. A worker that does not return
    /// to its reactor delays the connections there.
    MioPerWorker,
    /// As `Mio`, and on the first-party schedulers what the driving worker wakes is queued on it. It wakes another
    /// worker to drive at once only when a turn woke several tasks, so that light load stays on few workers; a watcher
    /// thread wakes one when nobody has looked at the sockets for a millisecond or two.
    MioFew,
    /// As `MioFew`, except that of the tasks one turn wakes the driving worker keeps the first and the rest go on the
    /// shared queue.
    MioFewShare,
}

impl Driver {
    /// The name the environment variable and benchmark reports use.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Reactor => "reactor",
            Self::Park => "park",
            Self::ReactorHome => "reactor-home",
            Self::Mio => "mio",
            Self::MioPerWorker => "mio-per-worker",
            Self::MioFew => "mio-few",
            Self::MioFewShare => "mio-few-share",
        }
    }

    pub const ALL: [Self; 7] = [
        Self::Reactor,
        Self::Park,
        Self::ReactorHome,
        Self::Mio,
        Self::MioPerWorker,
        Self::MioFew,
        Self::MioFewShare,
    ];

    /// Whether few workers drive and a watcher looks after the sockets.
    pub(crate) fn watched(self) -> bool {
        matches!(self, Self::MioFew | Self::MioFewShare)
    }

    /// Whether the sockets are on a `mio` reactor, where a look can be bounded.
    pub(crate) fn polls_mio(self) -> bool {
        matches!(self, Self::Mio | Self::MioPerWorker) || self.watched()
    }

    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|driver| driver.name() == name)
    }

    /// Drives `future` to completion on this worker thread. `reactor` is the runtime's own, which only the `mio`
    /// drivers have.
    fn run<F: Future>(self, reactor: Option<&Arc<reactor::Driven>>, future: F) -> F::Output {
        match (reactor, self) {
            (Some(reactor), _) => driving::block_on(reactor, future),
            (None, Self::Park) => park_on(future),
            (None, _) => async_io::block_on(future),
        }
    }
}

/// Wakes a thread that parks in [`park_on`]. The flag keeps a wake-up that a park inside a poll consumed.
struct Unpark {
    thread: thread::Thread,
    woken: AtomicBool,
}

impl Wake for Unpark {
    fn wake(self: Arc<Self>) {
        self.wake_by_ref();
    }

    fn wake_by_ref(self: &Arc<Self>) {
        self.woken.store(true, Ordering::Release);
        self.thread.unpark();
    }
}

fn park_on<F: Future>(future: F) -> F::Output {
    let unpark = Arc::new(Unpark {
        thread: thread::current(),
        woken: AtomicBool::new(false),
    });
    let waker = Waker::from(Arc::clone(&unpark));
    let mut cx = Context::from_waker(&waker);
    let mut future = pin!(future);
    loop {
        if let Poll::Ready(value) = future.as_mut().poll(&mut cx) {
            return value;
        }
        while !unpark.woken.swap(false, Ordering::Acquire) {
            thread::park();
        }
    }
}

/// What runs the tasks of one runtime.
#[derive(Clone)]
enum Engine {
    #[cfg(feature = "experimental-reference-scheduler")]
    Reference(Arc<Slot>),
    /// `scoped`: the workers make the runtime current, so that tasks carry no handle.
    Own {
        executor: Arc<Executor>,
        scoped: bool,
    },
}

impl Engine {
    #[cfg(feature = "experimental-reference-scheduler")]
    fn reference() -> Self {
        Self::Reference(Arc::new(Mutex::new(Some(Arc::new(
            ReferenceExecutor::new(),
        )))))
    }

    /// The first-party executor, as `make` builds it for `workers` workers. With none, there is one shared queue: the
    /// thread in `block_on` is the only one that runs tasks.
    fn own(workers: usize, scoped: bool, make: fn(usize) -> Executor, turns: Turns) -> Self {
        let executor = match workers {
            0 => Executor::new(1),
            _ => make(workers),
        };
        Self::Own {
            executor: Arc::new(turns.apply(executor)),
            scoped,
        }
    }
}

#[cfg(feature = "experimental-reference-scheduler")]
fn reference_executor(slot: &Slot) -> Option<Arc<ReferenceExecutor<'static>>> {
    slot.lock().unwrap_or_else(PoisonError::into_inner).clone()
}

struct NativeBackend(
    Engine,
    Arc<net::Sockets>,
    Option<Arc<Executor>>,
    Option<Arc<Executor>>,
    BlockingPool,
);

/// The socket state of the runtime `handle` belongs to, if it is one of this backend's.
pub(crate) fn sockets_of(handle: &RuntimeHandle) -> Option<Arc<net::Sockets>> {
    handle
        .backend::<NativeBackend>()
        .map(|backend| Arc::clone(&backend.1))
}

/// Whether `handle` belongs to a runtime of this backend.
#[must_use]
pub fn is_backend_of(handle: &RuntimeHandle) -> bool {
    handle.backend::<NativeBackend>().is_some()
}

impl Backend for NativeBackend {
    // The wrapped form reaches a backend only once its executor has gone, and a stopped backend drops what it is
    // given.
    fn spawn(&self, task: ErasedTask) {
        drop(task);
    }

    fn executor(&self) -> Option<Lent<'_>> {
        match &self.0 {
            Engine::Own { executor, scoped } => Some(Lent {
                executor,
                scoped: *scoped,
            }),
            #[cfg(feature = "experimental-reference-scheduler")]
            Engine::Reference(_) => None,
        }
    }

    fn blocking_pool(&self) -> Option<&BlockingPool> {
        Some(&self.4)
    }

    fn compute_executor(&self) -> Option<Lent<'_>> {
        let scoped = matches!(&self.0, Engine::Own { scoped: true, .. });
        self.2.as_ref().map(|executor| Lent { executor, scoped })
    }

    fn control_executor(&self) -> Option<Lent<'_>> {
        let scoped = matches!(&self.0, Engine::Own { scoped: true, .. });
        self.3.as_ref().map(|executor| Lent { executor, scoped })
    }

    fn schedules(&self, class: TaskClass) -> bool {
        match class {
            TaskClass::Cpu => self.2.is_some(),
            TaskClass::Control => self.3.is_some(),
            _ => false,
        }
    }

    #[cfg(feature = "experimental-reference-scheduler")]
    fn reference_executor(&self) -> Option<Arc<ReferenceExecutor<'static>>> {
        match &self.0 {
            #[cfg(feature = "experimental-reference-scheduler")]
            Engine::Reference(slot) => reference_executor(slot),
            Engine::Own { .. } => None,
        }
    }

    fn sleep_until(&self, deadline: Instant) -> BoxFuture<'static, ()> {
        #[cfg(feature = "counters")]
        let sockets = Arc::clone(&self.1);
        Box::pin(async move {
            // The first poll is what registers it.
            #[cfg(feature = "counters")]
            sockets.timers.fetch_add(1, Ordering::Relaxed);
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

/// What one worker thread does until `stopped` closes. What it needs of the engine is taken here, on the thread that
/// starts it: a task may have shut the runtime down before the worker first runs.
fn worker(
    engine: &Engine,
    driver: Driver,
    handle: &RuntimeHandle,
    sockets: &net::Sockets,
    index: usize,
    stopped: async_channel::Receiver<()>,
) -> Box<dyn FnOnce() + Send> {
    let reactor = sockets.reactor_of(index);
    match engine {
        #[cfg(feature = "experimental-reference-scheduler")]
        Engine::Reference(slot) => {
            let executor = reference_executor(slot).expect("the runtime has not been shut down");
            Box::new(move || {
                driver.run(
                    reactor.as_ref(),
                    executor.run(async move {
                        let _ = stopped.recv().await;
                    }),
                );
            })
        }
        Engine::Own { executor, scoped } => {
            let current = scoped.then(|| handle.clone());
            // Taken here and not on the worker's thread, so that a worker's place among the executor's follows the order
            // the workers are made in, as its reactor's does.
            let run = executor.run();
            Box::new(move || {
                let _entered = current.as_ref().map(RuntimeHandle::enter);
                let _identity = matches!(
                    driver,
                    Driver::ReactorHome
                        | Driver::MioPerWorker
                        | Driver::MioFew
                        | Driver::MioFewShare
                )
                .then(|| run.hold_identity());
                driver.run(reactor.as_ref(), async {
                    let mut run = pin!(run);
                    let mut stop = pin!(stopped.recv());
                    poll_fn(|cx| {
                        if stop.as_mut().poll(cx).is_ready() {
                            return Poll::Ready(());
                        }
                        run.as_mut().poll(cx)
                    })
                    .await;
                });
            })
        }
    }
}

fn at_least_one(workers: usize) -> io::Result<usize> {
    if workers == 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "a multi-thread runtime needs at least one worker thread",
        ));
    }
    Ok(workers)
}

/// A native runtime: worker threads that run an executor, or no workers and an executor that runs inside
/// [`Runtime::block_on`].
pub struct Runtime {
    handle: RuntimeHandle,
    sockets: Arc<net::Sockets>,
    engine: Engine,
    stop: async_channel::Sender<()>,
    workers: Vec<JoinHandle<()>>,
    /// Runs [`TaskClass::Cpu`] tasks on workers of its own, which serve no I/O.
    compute: Option<Arc<Executor>>,
    /// Runs [`TaskClass::Control`] tasks on workers of its own, which run nothing else.
    control: Option<Arc<Executor>>,
    /// The threads of both.
    side_workers: Vec<JoinHandle<()>>,
    /// The threads of [`RuntimeHandle::spawn_blocking`], which serve nothing else.
    blocking: BlockingPool,
    /// What it was settled to run with.
    settings: Vec<(&'static str, String)>,
}

impl Runtime {
    /// A runtime with `workers` threads. Zero workers is the current-thread form.
    #[allow(clippy::disallowed_methods)]
    fn start(
        engine: Engine,
        driver: Driver,
        workers: usize,
        tuning: Tuning,
        lookups: net::Lookups,
        side: Side,
        limits: BlockingLimits,
    ) -> io::Result<Self> {
        limits.check()?;
        let blocking = BlockingPool::new(limits, |work| {
            thread::Builder::new()
                .name("turul-rt-native-blocking".to_owned())
                .spawn(work)
                .map(drop)
        });
        let Side {
            compute,
            lending,
            control,
        } = side;
        let compute_count = compute.map_or(0, |(workers, _)| workers);
        let control_count = control.map_or(0, |(workers, _)| workers);
        // The workers of each share one queue, so of the settings for turns only their length applies.
        let shared_queue = |(workers, turns): (usize, Turns)| {
            let turns = Turns {
                turn: turns.turn,
                ..Turns::default()
            };
            Arc::new(turns.apply(Executor::new(workers)))
        };
        let compute = compute.map(shared_queue);
        let control = control.map(shared_queue);
        // Before any worker of either starts.
        if let (Some(compute), Some(most), Engine::Own { executor, .. }) =
            (&compute, lending, &engine)
        {
            compute.lend_to(executor, most);
        }
        let sockets = Arc::new(net::Sockets::new(driver, workers, tuning, lookups)?);
        let handle = RuntimeHandle::new(NativeBackend(
            engine.clone(),
            sockets.clone(),
            compute.clone(),
            control.clone(),
            blocking.clone(),
        ));
        let (stop, stopped) = async_channel::bounded::<()>(1);
        let mut threads = Vec::with_capacity(workers);
        for index in 0..workers {
            let thread = thread::Builder::new()
                .name(format!("turul-rt-native-{index}"))
                .spawn(worker(
                    &engine,
                    driver,
                    &handle,
                    &sockets,
                    index,
                    stopped.clone(),
                ));
            // Without all its workers there is no runtime, and nothing would end a watcher.
            threads.push(thread.inspect_err(|_| sockets.close())?);
        }
        let scoped = matches!(&engine, Engine::Own { scoped: true, .. });
        let mut side_workers = Vec::with_capacity(compute_count + control_count);
        for (role, executor, count) in [
            ("compute", &compute, compute_count),
            ("control", &control, control_count),
        ] {
            let Some(executor) = executor else { continue };
            for index in 0..count {
                let run = executor.run();
                let current = scoped.then(|| handle.clone());
                let stopped = stopped.clone();
                let thread = thread::Builder::new()
                    .name(format!("turul-rt-native-{role}-{index}"))
                    .spawn(move || {
                        let _entered = current.as_ref().map(RuntimeHandle::enter);
                        async_io::block_on(async {
                            let mut run = pin!(run);
                            let mut stop = pin!(stopped.recv());
                            poll_fn(|cx| {
                                if stop.as_mut().poll(cx).is_ready() {
                                    return Poll::Ready(());
                                }
                                run.as_mut().poll(cx)
                            })
                            .await;
                        });
                    });
                side_workers.push(thread.inspect_err(|_| sockets.close())?);
            }
        }
        Ok(Self {
            sockets,
            handle,
            engine,
            stop,
            workers: threads,
            compute,
            control,
            side_workers,
            blocking,
            settings: Vec::new(),
        })
    }

    fn settled(options: Options, workers: usize) -> io::Result<Self> {
        Self::settled_by(options, workers, &variable)
    }

    /// [`Runtime::settled`], with `variable` standing for the environment.
    fn settled_by(
        options: Options,
        workers: usize,
        variable: &impl Fn(&str) -> io::Result<Option<String>>,
    ) -> io::Result<Self> {
        let chosen = options.settle(workers, variable)?;
        if chosen.scheduler == Scheduler::Reference
            && !cfg!(feature = "experimental-reference-scheduler")
        {
            return Err(inapplicable(
                "the reference scheduler needs the feature experimental-reference-scheduler".into(),
            ));
        }
        let engine = chosen.scheduler.engine_with(workers, chosen.turns);
        let blocking = options.blocking.unwrap_or_default();
        let mut runtime = Self::start(
            engine,
            chosen.driver,
            workers,
            chosen.tuning,
            net::Lookups::new(chosen.dns_lookups, chosen.dns_waiting),
            Side {
                compute: chosen.compute_workers.map(|count| (count, chosen.turns)),
                lending: chosen.compute_lending,
                control: chosen.control_workers.map(|count| (count, chosen.turns)),
            },
            blocking,
        )?;
        runtime.settings = chosen.report(workers, blocking);
        // A build that counts costs more than one that does not, so a measurement has to be able to tell.
        #[cfg(feature = "counters")]
        runtime.settings.push(("counters", "yes".to_owned()));
        Ok(runtime)
    }

    /// A runtime on `workers` threads (at least one), with the settings the environment and the defaults give.
    pub fn multi_thread(workers: usize) -> io::Result<Self> {
        Self::multi_thread_with(Options::new(), workers)
    }

    /// A runtime whose tasks run on the thread that calls [`Runtime::block_on`], while it is blocked there.
    pub fn current_thread() -> io::Result<Self> {
        Self::current_thread_with(Options::new())
    }

    /// A runtime on `workers` threads (at least one) with `options`; a [`Scheduler`] stands for the options that name
    /// only it.
    pub fn multi_thread_with(options: impl Into<Options>, workers: usize) -> io::Result<Self> {
        Self::settled(options.into(), at_least_one(workers)?)
    }

    /// A current-thread runtime with `options`.
    pub fn current_thread_with(options: impl Into<Options>) -> io::Result<Self> {
        Self::settled(options.into(), 0)
    }

    pub fn handle(&self) -> RuntimeHandle {
        self.handle.clone()
    }

    /// What the runtime has done since it started: a candidate's scheduler (nothing of it on the reference), the drivers
    /// of its own reactors and their watcher, and the timers registered.
    #[cfg(feature = "counters")]
    #[doc(hidden)]
    #[must_use]
    pub fn counts(&self) -> Vec<(&'static str, u64)> {
        let mut counts = match &self.engine {
            #[cfg(feature = "experimental-reference-scheduler")]
            Engine::Reference(_) => Vec::new(),
            Engine::Own { executor, .. } => executor.counts(),
        };
        counts.extend(self.sockets.counts());
        counts
    }

    /// How many wake-ups the first-party executor has issued, for a benchmark; none for the reference.
    #[doc(hidden)]
    #[must_use]
    pub fn wake_ups(&self) -> Option<usize> {
        match &self.engine {
            #[cfg(feature = "experimental-reference-scheduler")]
            Engine::Reference(_) => None,
            Engine::Own { executor, .. } => Some(executor.wake_ups()),
        }
    }

    /// The settings in force, by name, for the evidence of a measurement. The names and values may change.
    #[doc(hidden)]
    #[must_use]
    pub fn settings(&self) -> Vec<(&'static str, String)> {
        self.settings.clone()
    }

    /// Drives `future` to completion on the calling thread. `RuntimeHandle::current()` returns this runtime's handle
    /// inside it.
    pub fn block_on<F: Future>(&self, future: F) -> F::Output {
        let _entered = self.handle.enter();
        if !self.workers.is_empty() {
            // Called by a task, what waits for this worker alone must be able to run elsewhere meanwhile.
            let serving = match &self.engine {
                Engine::Own { executor, .. } => Some(executor),
                #[cfg(feature = "experimental-reference-scheduler")]
                Engine::Reference(_) => None,
            };
            let _left = [serving, self.compute.as_ref(), self.control.as_ref()]
                .into_iter()
                .flatten()
                .find_map(|executor| executor.leave_identity());
            // Called by a task, this is a worker that may be the only one to serve a reactor of the runtime's own.
            if let Some(reactor) = self
                .own_worker()
                .and_then(|index| self.sockets.reactor_of(index))
            {
                return driving::block_on(&reactor, future);
            }
            return async_io::block_on(future);
        }
        match &self.engine {
            #[cfg(feature = "experimental-reference-scheduler")]
            Engine::Reference(slot) => {
                let executor =
                    reference_executor(slot).expect("the runtime has not been shut down");
                async_io::block_on(executor.run(future))
            }
            Engine::Own { executor, .. } => {
                let mut run = pin!(executor.run());
                let mut future = pin!(future);
                async_io::block_on(poll_fn(|cx| {
                    // The future may enter `block_on` again, and a task queued there must wake that one.
                    run.step_away();
                    if let Poll::Ready(value) = future.as_mut().poll(cx) {
                        return Poll::Ready(value);
                    }
                    let _ = run.as_mut().poll(cx);
                    Poll::Pending
                }))
            }
        }
    }

    /// Stops the workers and drops the executor, which cancels the tasks still pending.
    ///
    /// Called on one of the runtime's own workers, as when a task drops the last owner of its runtime, it waits for no
    /// worker: a thread cannot wait for itself, and a task must not block on the others. A first-party scheduler runs no
    /// task from then on, and each worker ends once the poll it is in returns. A worker on the reference scheduler may
    /// run up to 200 more queued tasks first, and the pending tasks are cancelled when the last worker ends.
    ///
    /// The reference scheduler has one gap: a task that another thread wakes while the executor is being dropped can be
    /// left queued for ever, so that its future is not dropped and its handle does not resolve.
    pub fn shutdown(&mut self) {
        // No job is accepted from here, and those waiting are discarded.
        self.blocking.close();
        let current = thread::current().id();
        let on_side = self
            .side_workers
            .iter()
            .any(|worker| worker.thread().id() == current);
        let on_worker = on_side || self.own_worker().is_some();
        if on_worker {
            // Dropping a join handle detaches its thread.
            self.workers.clear();
            self.side_workers.clear();
        }
        match &self.engine {
            #[cfg(feature = "experimental-reference-scheduler")]
            Engine::Reference(slot) => {
                // The executor is dropped after the lock is released: dropping it runs the destructors of the tasks it
                // holds, and a destructor may spawn, which takes the lock.
                let executor = slot.lock().unwrap_or_else(PoisonError::into_inner).take();
                drop(executor);
                self.stop.close();
                self.join_workers();
            }
            Engine::Own { executor, .. } => {
                let executor = Arc::clone(executor);
                // Workers stop first, so that no task runs once the executor drops the ones it holds. Workers that are
                // not waited for may still be polling: the executor runs no task it takes after its queues closed.
                self.stop.close();
                self.join_workers();
                executor.shutdown();
                for side in [&self.compute, &self.control].into_iter().flatten() {
                    side.shutdown();
                }
            }
        }
        // The tasks have gone; what still waits on a socket of this runtime does so from elsewhere.
        self.sockets.close();
        // Last, so that a job waiting for one of those tasks has seen it go.
        if !on_worker {
            self.blocking.wait();
        }
    }

    /// Shuts down as dropping the runtime does, waiting `grace` for running blocking jobs instead of the configured time.
    pub fn shutdown_timeout(self, grace: Duration) {
        self.blocking.set_shutdown_grace(grace);
        drop(self);
    }

    /// Which of its workers the calling thread is, if any.
    fn own_worker(&self) -> Option<usize> {
        let current = thread::current().id();
        self.workers
            .iter()
            .position(|worker| worker.thread().id() == current)
    }

    fn join_workers(&mut self) {
        for worker in self.workers.drain(..).chain(self.side_workers.drain(..)) {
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
