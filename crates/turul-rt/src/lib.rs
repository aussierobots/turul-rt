#![forbid(unsafe_code)]
// A build with no backend still compiles, so that the choice can be checked in one; there is then nothing to start, and
// what would start it is unreachable.
#![cfg_attr(
    not(any(native_backend, tokio_backend, target_arch = "wasm32")),
    allow(
        dead_code,
        unused_variables,
        unused_mut,
        unreachable_code,
        clippy::match_single_binding,
        clippy::drop_non_drop
    )
)]

//! `turul-rt`: the runtime an application starts and uses. It re-exports the contract, `turul-rt-core`, and is the one
//! place that knows which backends exist. Cargo features make backends available and add to one another; which one a
//! runtime runs on is chosen when it is built, by [`Builder::backend`] or else the environment variable [`BACKEND`]. A
//! program holds a [`Runtime`] and a `RuntimeHandle` and names no backend type. [`macro@main`] builds one through the
//! same [`Builder`]. A library depends on the contract, not on this crate.
//!
//! On `wasm32` there is one backend, `wasm`, which the host's event loop drives; a build for it needs no other manifest
//! line and no other import. It has no worker threads, scheduler or sockets, and in a browser no [`Runtime::block_on`].

// The attributes expand to `::turul_rt`, which this crate's own tests must resolve.
#[cfg(test)]
extern crate self as turul_rt;

pub mod net;

#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
use std::future::Future;
use std::io;

pub use turul_rt_core::*;
pub use turul_rt_macros::{main, test};

mod current;

/// What an application imports, for `use turul_rt::prelude::*;`: the contract's everyday items, the [`Runtime`], its
/// sockets and the functions on the current runtime. It names no backend, and holds the same items whatever features are on.
pub mod prelude {
    pub use turul_rt_core::prelude::*;

    pub use crate::Runtime;
    pub use crate::net::{Net, TcpListener, TcpStream};
    pub use crate::{sleep, sleep_until, spawn, spawn_blocking, timeout};
}

pub use current::{sleep, sleep_until, spawn, spawn_blocking, timeout};

/// What only the native backend takes, for [`Builder::native`]. It is experimental.
#[cfg(native_backend)]
pub mod native {
    pub use turul_rt_native::{Driver, NextTask, Options, Profile, Scheduler, Summon, Turn};
}

/// The environment variable that names the backend to run on.
pub const BACKEND: &str = "TURUL_BACKEND";

/// The environment variable that sets [`Builder::max_reserved_tasks`] where code does not.
pub const MAX_RESERVED_TASKS: &str = "TURUL_MAX_RESERVED_TASKS";

/// The environment variable that sets [`Builder::max_blocking_threads`] where code does not.
pub const MAX_BLOCKING_THREADS: &str = "TURUL_MAX_BLOCKING_THREADS";

/// The environment variable that sets [`Builder::max_waiting_blocking_jobs`] where code does not.
pub const MAX_WAITING_BLOCKING_JOBS: &str = "TURUL_MAX_WAITING_BLOCKING_JOBS";

/// The environment variable that sets [`Builder::blocking_idle_timeout`], in milliseconds, where code does not.
pub const BLOCKING_IDLE_TIMEOUT_MS: &str = "TURUL_BLOCKING_IDLE_TIMEOUT_MS";

/// The environment variable that sets [`Builder::blocking_shutdown_grace`], in milliseconds, where code does not.
pub const BLOCKING_SHUTDOWN_GRACE_MS: &str = "TURUL_BLOCKING_SHUTDOWN_GRACE_MS";

/// The backend a runtime starts on when none is named.
const DEFAULT: &str = if cfg!(target_arch = "wasm32") {
    "wasm"
} else {
    "native"
};

/// What a backend is asked to start.
struct Settings {
    /// `None` for a current-thread runtime.
    workers: Option<usize>,
    /// The name of one of the native backend's profiles, when one is asked for.
    #[cfg(native_backend)]
    profile: Option<String>,
    /// The name of one of the backend's schedulers, when one is asked for.
    #[cfg(native_backend)]
    scheduler: Option<String>,
    #[cfg(native_backend)]
    driver: Option<String>,
    #[cfg(native_backend)]
    turn: Option<String>,
    #[cfg(native_backend)]
    admit_shared: Option<bool>,
    #[cfg(native_backend)]
    fresh_first: Option<usize>,
    #[cfg(native_backend)]
    watch_period: Option<std::time::Duration>,
    #[cfg(native_backend)]
    summon: Option<String>,
    #[cfg(native_backend)]
    busy_events: Option<usize>,
    #[cfg(native_backend)]
    busy_wake: Option<bool>,
    #[cfg(native_backend)]
    steal_half: Option<bool>,
    #[cfg(native_backend)]
    next_task_slot: Option<String>,
    #[cfg(native_backend)]
    next_task_newest: Option<bool>,
    #[cfg(native_backend)]
    max_dns_lookups: Option<usize>,
    #[cfg(native_backend)]
    max_waiting_dns_lookups: Option<usize>,
    #[cfg(native_backend)]
    compute_workers: Option<usize>,
    #[cfg(native_backend)]
    compute_lending: Option<usize>,
    #[cfg(native_backend)]
    control_workers: Option<usize>,
    /// What only the native backend takes.
    #[cfg(native_backend)]
    native: Option<turul_rt_native::Options>,
    #[cfg(tokio_backend)]
    tokio: turul_rt_tokio::Options,
    #[cfg(any(native_backend, tokio_backend))]
    blocking: BlockingSettings,
}

/// The limits of blocking work that code or a variable set.
#[cfg_attr(not(any(native_backend, tokio_backend)), allow(dead_code))]
#[derive(Clone, Copy, Debug, Default)]
struct BlockingSettings {
    max_threads: Option<usize>,
    max_waiting_jobs: Option<usize>,
    idle_timeout: Option<Duration>,
    shutdown_grace: Option<Duration>,
}

impl BlockingSettings {
    /// `self`, with what code left unset read from `variable`.
    #[cfg(any(native_backend, tokio_backend))]
    fn filled(mut self, variable: impl Fn(&str) -> io::Result<Option<usize>>) -> io::Result<Self> {
        let millis = |name| -> io::Result<Option<Duration>> {
            Ok(variable(name)?.map(|millis| Duration::from_millis(millis as u64)))
        };
        if self.max_threads.is_none() {
            self.max_threads = variable(MAX_BLOCKING_THREADS)?;
        }
        if self.max_waiting_jobs.is_none() {
            self.max_waiting_jobs = variable(MAX_WAITING_BLOCKING_JOBS)?;
        }
        if self.idle_timeout.is_none() {
            self.idle_timeout = millis(BLOCKING_IDLE_TIMEOUT_MS)?;
        }
        if self.shutdown_grace.is_none() {
            self.shutdown_grace = millis(BLOCKING_SHUTDOWN_GRACE_MS)?;
        }
        if self.max_threads == Some(0) {
            return Err(invalid(&format!(
                "the blocking threads ({MAX_BLOCKING_THREADS} or max_blocking_threads) are at least 1"
            )));
        }
        Ok(self)
    }

    /// Whether anything was set.
    #[cfg(native_backend)]
    fn any(self) -> bool {
        self.max_threads.is_some()
            || self.max_waiting_jobs.is_some()
            || self.idle_timeout.is_some()
            || self.shutdown_grace.is_some()
    }

    /// The limits to start a backend with: what was set, and the defaults for the rest.
    #[cfg(any(native_backend, tokio_backend))]
    fn limits(self) -> BlockingLimits {
        let mut limits = BlockingLimits::default();
        limits.max_threads = self.max_threads.unwrap_or(limits.max_threads);
        limits.max_waiting_jobs = self.max_waiting_jobs.unwrap_or(limits.max_waiting_jobs);
        limits.idle_timeout = self.idle_timeout.unwrap_or(limits.idle_timeout);
        limits.shutdown_grace = self.shutdown_grace.unwrap_or(limits.shutdown_grace);
        limits
    }
}

/// The whole number the variable `name` holds, if it is set.
#[cfg(any(native_backend, tokio_backend))]
fn number(name: &str) -> io::Result<Option<usize>> {
    match std::env::var(name) {
        Ok(text) => Ok(Some(text.parse().map_err(|_| {
            invalid(&format!("{name} is not a whole number: {text:?}"))
        })?)),
        Err(std::env::VarError::NotPresent) => Ok(None),
        Err(error) => Err(invalid(&format!("{name}: {error}"))),
    }
}

type Start = fn(&Settings) -> io::Result<Inner>;

/// Every backend this build contains, by name. The order says nothing: none has precedence over another.
const BACKENDS: &[(&str, Start)] = &[
    #[cfg(native_backend)]
    ("native", start_native),
    #[cfg(tokio_backend)]
    ("tokio", start_tokio),
    #[cfg(target_arch = "wasm32")]
    ("wasm", start_wasm),
];

#[cfg(target_arch = "wasm32")]
fn start_wasm(settings: &Settings) -> io::Result<Inner> {
    if settings.workers.is_some() {
        return Err(unsupported("wasm has no worker threads".to_owned()));
    }
    Ok(Inner::Wasm(turul_rt_wasm::Runtime::new()))
}

/// The workers of a multi-thread runtime when none are asked for; `None` on `wasm32`, which has no threads.
#[cfg(not(target_arch = "wasm32"))]
fn default_workers() -> io::Result<Option<usize>> {
    Ok(Some(std::thread::available_parallelism()?.get()))
}

#[cfg(target_arch = "wasm32")]
#[allow(clippy::unnecessary_wraps)]
fn default_workers() -> io::Result<Option<usize>> {
    Ok(None)
}

#[cfg(native_backend)]
fn start_native(settings: &Settings) -> io::Result<Inner> {
    let mut options = settings.native.unwrap_or_default();
    if let Some(name) = &settings.scheduler {
        if options.named_scheduler().is_some() {
            return Err(invalid(
                "a scheduler is named twice, by `scheduler` and by the native options",
            ));
        }
        let scheduler = turul_rt_native::Scheduler::parse(name)
            .ok_or_else(|| unsupported(format!("native has no scheduler {name:?}")))?;
        options = options.scheduler(scheduler);
    }
    if let Some(name) = &settings.driver {
        if options.named_driver().is_some() {
            return Err(twice("driver"));
        }
        let driver = turul_rt_native::Driver::parse(name)
            .ok_or_else(|| unsupported(format!("native has no driver {name:?}")))?;
        options = options.driver(driver);
    }
    if let Some(name) = &settings.profile {
        if options.named_profile().is_some() {
            return Err(twice("profile"));
        }
        let profile = turul_rt_native::Profile::parse(name)
            .ok_or_else(|| unsupported(format!("native has no profile {name:?}")))?;
        options = options.profile(profile);
    }
    if let Some(text) = &settings.turn {
        if options.named_turn().is_some() {
            return Err(twice("turn"));
        }
        let turn = turul_rt_native::Turn::parse(text)
            .ok_or_else(|| unsupported(format!("native has no turn {text:?}")))?;
        options = options.turn(turn);
    }
    if let Some(admit) = settings.admit_shared {
        if options.named_admit_shared().is_some() {
            return Err(twice("admission from the shared queue"));
        }
        options = options.admit_shared(admit);
    }
    if let Some(waits) = settings.fresh_first {
        if options.named_fresh_first().is_some() {
            return Err(twice("bound on woken tasks ahead of yielded ones"));
        }
        options = options.fresh_first(waits);
    }
    if let Some(period) = settings.watch_period {
        if options.named_watch_period().is_some() {
            return Err(twice("watcher period"));
        }
        options = options.watch_period(period);
    }
    if let Some(name) = &settings.summon {
        if options.named_summon().is_some() {
            return Err(twice("second wake-up"));
        }
        let summon = turul_rt_native::Summon::parse(name)
            .ok_or_else(|| unsupported(format!("native has no choice of summons {name:?}")))?;
        options = options.summon(summon);
    }
    if let Some(most) = settings.busy_events {
        if options.named_busy_events().is_some() {
            return Err(twice("bound on the events of a busy look"));
        }
        options = options.busy_events(most);
    }
    if let Some(wake) = settings.busy_wake {
        if options.named_busy_wake().is_some() {
            return Err(twice("wake-up after a full busy look"));
        }
        options = options.busy_wake(wake);
    }
    if let Some(half) = settings.steal_half {
        if options.named_steal_half().is_some() {
            return Err(twice("choice of stealing half a queue"));
        }
        options = options.steal_half(half);
    }
    if let Some(name) = &settings.next_task_slot {
        if options.named_next_task_slot().is_some() {
            return Err(twice("choice of next-task slot"));
        }
        let slot = turul_rt_native::NextTask::parse(name)
            .ok_or_else(|| unsupported(format!("native has no next-task slot {name:?}")))?;
        options = options.next_task_slot(slot);
    }
    if let Some(newest) = settings.next_task_newest {
        if options.named_next_task_newest().is_some() {
            return Err(twice("choice of whether the newest task takes the slot"));
        }
        options = options.next_task_newest(newest);
    }
    if let Some(most) = settings.max_dns_lookups {
        if options.named_max_dns_lookups().is_some() {
            return Err(twice("limit on name lookups under way"));
        }
        options = options.max_dns_lookups(most);
    }
    if let Some(workers) = settings.compute_workers {
        if options.named_compute_workers().is_some() {
            return Err(twice("number of compute workers"));
        }
        options = options.compute_workers(workers);
    }
    if let Some(workers) = settings.compute_lending {
        if options.named_compute_lending().is_some() {
            return Err(twice("number of workers lent to computing"));
        }
        options = options.compute_lending(workers);
    }
    if let Some(workers) = settings.control_workers {
        if options.named_control_workers().is_some() {
            return Err(twice("number of control workers"));
        }
        options = options.control_workers(workers);
    }
    if let Some(most) = settings.max_waiting_dns_lookups {
        if options.named_max_waiting_dns_lookups().is_some() {
            return Err(twice("limit on name lookups waiting"));
        }
        options = options.max_waiting_dns_lookups(most);
    }
    // Limits named in the native options are code's and complete; a variable does not change them.
    if options.named_blocking().is_none() {
        options = options.blocking(settings.blocking.filled(number)?.limits());
    } else if settings.blocking.any() {
        return Err(twice("limits of blocking work"));
    }
    Ok(Inner::Native(match settings.workers {
        Some(workers) => turul_rt_native::Runtime::multi_thread_with(options, workers)?,
        None => turul_rt_native::Runtime::current_thread_with(options)?,
    }))
}

#[cfg(native_backend)]
fn twice(setting: &str) -> io::Error {
    invalid(&format!(
        "the {setting} is set twice, by the builder and by the native options"
    ))
}

#[cfg(tokio_backend)]
fn start_tokio(settings: &Settings) -> io::Result<Inner> {
    let options = settings
        .tokio
        .blocking(settings.blocking.filled(number)?.limits());
    Ok(Inner::Tokio(match settings.workers {
        Some(workers) => turul_rt_tokio::Runtime::multi_thread_with(options, workers)?,
        None => turul_rt_tokio::Runtime::current_thread_with(options)?,
    }))
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message.to_owned())
}

fn unsupported(message: String) -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, message)
}

/// The names of the backends this build contains.
#[must_use]
pub fn available() -> Vec<&'static str> {
    BACKENDS.iter().map(|(name, _)| *name).collect()
}

/// Which of `available` to run on, given what was asked for. A name that is asked for must be there. With none asked
/// for it is [`DEFAULT`], and a build without that fails: falling back to whatever else is there would change what runs
/// once another feature added the default.
fn choose<'a>(asked: Option<&str>, available: &[&'a str]) -> io::Result<&'a str> {
    let name = asked.unwrap_or(DEFAULT);
    available
        .iter()
        .find(|backend| **backend == name)
        .copied()
        .ok_or_else(|| {
            let why = match asked {
                Some(name) => format!("the backend {name:?} is not in this build"),
                None => format!("{BACKEND} is not set and {DEFAULT:?} is not in this build"),
            };
            unsupported(format!("{why}; it contains {available:?}"))
        })
}

/// Which backend something belongs to, without the runtime.
#[derive(Clone, Copy, Debug)]
enum Kind {
    #[cfg(native_backend)]
    Native,
    #[cfg(tokio_backend)]
    Tokio,
    /// It has no sockets; a runtime still says which backend it is on.
    #[cfg(target_arch = "wasm32")]
    Wasm,
}

impl Kind {
    /// The backend `handle` belongs to, if this build has its sockets.
    #[cfg_attr(target_arch = "wasm32", allow(unused_variables))]
    fn of(handle: &RuntimeHandle) -> io::Result<Self> {
        #[cfg(native_backend)]
        if turul_rt_native::is_backend_of(handle) {
            return Ok(Self::Native);
        }
        #[cfg(tokio_backend)]
        if turul_rt_tokio::is_backend_of(handle) {
            return Ok(Self::Tokio);
        }
        Err(unsupported(
            "there are no sockets in this build for the current runtime's backend".to_owned(),
        ))
    }
}

enum Inner {
    #[cfg(native_backend)]
    Native(turul_rt_native::Runtime),
    #[cfg(tokio_backend)]
    Tokio(turul_rt_tokio::Runtime),
    #[cfg(target_arch = "wasm32")]
    Wasm(turul_rt_wasm::Runtime),
}

/// Sets up a [`Runtime`]. Unset, it is a multi-thread runtime with a worker for each processor, on the backend
/// [`BACKEND`] names or the default one.
#[derive(Debug, Default, Clone)]
#[must_use]
pub struct Builder {
    backend: Option<String>,
    profile: Option<String>,
    scheduler: Option<String>,
    driver: Option<String>,
    turn: Option<String>,
    admit_shared: Option<bool>,
    fresh_first: Option<usize>,
    watch_period: Option<std::time::Duration>,
    summon: Option<String>,
    busy_events: Option<usize>,
    busy_wake: Option<bool>,
    steal_half: Option<bool>,
    next_task_slot: Option<String>,
    next_task_newest: Option<bool>,
    max_dns_lookups: Option<usize>,
    max_waiting_dns_lookups: Option<usize>,
    max_reserved_tasks: Option<usize>,
    blocking: BlockingSettings,
    worker_threads: Option<usize>,
    current_thread: bool,
    compute_workers: Option<usize>,
    compute_lending: Option<usize>,
    control_workers: Option<usize>,
    tokio_event_interval: Option<u32>,
    tokio_global_queue_interval: Option<u32>,
    tokio_busy_events: Option<usize>,
    tokio_eager_driver_handoff: Option<bool>,
    tokio_lifo_slot: Option<bool>,
    #[cfg(native_backend)]
    native: Option<native::Options>,
}

impl Builder {
    /// Runs on the backend called `name`, whatever the environment says.
    pub fn backend(mut self, name: impl Into<String>) -> Self {
        self.backend = Some(name.into());
        self
    }

    /// Sets the native backend for a kind of workload, by the name of one of its profiles, such as `mixed-compute`.
    /// What else is set in code overrides it, and no environment variable does. A runtime on another backend refuses
    /// it. Experimental.
    pub fn profile(mut self, name: impl Into<String>) -> Self {
        self.profile = Some(name.into());
        self
    }

    /// Uses the backend's scheduler called `name`. Which schedulers there are is the backend's affair, and not every
    /// backend has a choice.
    pub fn scheduler(mut self, name: impl Into<String>) -> Self {
        self.scheduler = Some(name.into());
        self
    }

    /// Waits and serves sockets with the backend's driver called `name`, such as native's `mio-few`. Experimental.
    pub fn driver(mut self, name: impl Into<String>) -> Self {
        self.driver = Some(name.into());
        self
    }

    /// How long a worker runs tasks before it looks for sockets and timers, as `tasks:64`, `elapsed:1000` or
    /// `adaptive:1000`, the times in microseconds. Experimental, and native's alone.
    pub fn turn(mut self, turn: impl Into<String>) -> Self {
        self.turn = Some(turn.into());
        self
    }

    /// Whether a task that yields lets one task of the shared queue go ahead of it. Experimental, and native's alone.
    pub fn admit_shared(mut self, admit: bool) -> Self {
        self.admit_shared = Some(admit);
        self
    }

    /// How often the watcher of native's `mio-few` driver looks for a driver. Experimental, and native's alone.
    pub fn watch_period(mut self, period: std::time::Duration) -> Self {
        self.watch_period = Some(period);
        self
    }

    /// Has a worker of native's `worker-local-handoff` run woken tasks ahead of its yielded ones, the oldest of which
    /// runs once `waits` others have gone ahead of it. Experimental, and native's alone.
    pub fn fresh_first(mut self, waits: usize) -> Self {
        self.fresh_first = Some(waits);
        self
    }

    /// Which turns of native's `mio-few` driver summon a second worker: `never`, `several` or `any`. Experimental, and
    /// native's alone.
    pub fn summon(mut self, summon: impl Into<String>) -> Self {
        self.summon = Some(summon.into());
        self
    }

    /// The most socket events a busy worker of native's `mio` drivers takes when it looks without waiting.
    /// Experimental, and native's alone.
    pub fn busy_events(mut self, most: usize) -> Self {
        self.busy_events = Some(most);
        self
    }

    /// Whether a full bounded look of a native worker wakes a worker that stands by. Experimental, and native's alone.
    pub fn busy_wake(mut self, wake: bool) -> Self {
        self.busy_wake = Some(wake);
        self
    }

    /// Whether a native worker that steals takes up to half of another's queue, not one task. Experimental, and
    /// native's alone.
    pub fn steal_half(mut self, half: bool) -> Self {
        self.steal_half = Some(half);
        self
    }

    /// Native's next-task slot, `shared` or `private`: what a running task spawns or wakes is run by its worker before
    /// its queue. A private slot is not taken by other workers, so what is in it waits for the running poll.
    /// Experimental, and native's alone.
    pub fn next_task_slot(mut self, slot: impl Into<String>) -> Self {
        self.next_task_slot = Some(slot.into());
        self
    }

    /// Whether the newest task takes native's next-task slot from the one in it. Experimental, and native's alone.
    pub fn next_task_newest(mut self, newest: bool) -> Self {
        self.next_task_newest = Some(newest);
        self
    }

    /// The most name lookups native has under way at once: 64 unless set. Experimental, and native's alone.
    pub fn max_dns_lookups(mut self, most: usize) -> Self {
        self.max_dns_lookups = Some(most);
        self
    }

    /// The most name lookups waiting for a place in native at once: no limit unless set. Experimental, and native's
    /// alone.
    pub fn max_waiting_dns_lookups(mut self, most: usize) -> Self {
        self.max_waiting_dns_lookups = Some(most);
        self
    }

    /// Sets what only the native backend takes: its scheduler, driver and turns. They are experimental. A runtime
    /// that runs on another backend ignores them, a profile excepted, which is refused there.
    #[cfg(native_backend)]
    pub fn native(mut self, options: native::Options) -> Self {
        self.native = Some(options);
        self
    }

    /// How many tasks a tokio worker runs before it looks for I/O and timers. Tokio's alone.
    pub fn tokio_event_interval(mut self, value: u32) -> Self {
        self.tokio_event_interval = Some(value);
        self
    }

    /// How many tasks a tokio worker runs before it takes one from the shared queue. Tokio's alone.
    pub fn tokio_global_queue_interval(mut self, value: u32) -> Self {
        self.tokio_global_queue_interval = Some(value);
        self
    }

    /// The most events a busy tokio worker takes in one look. Tokio's alone.
    pub fn tokio_busy_events(mut self, value: usize) -> Self {
        self.tokio_busy_events = Some(value);
        self
    }

    /// Whether tokio hands its drivers on eagerly. Needs a build with `--cfg tokio_unstable`. Tokio's alone.
    pub fn tokio_eager_driver_handoff(mut self, value: bool) -> Self {
        self.tokio_eager_driver_handoff = Some(value);
        self
    }

    /// Whether a tokio worker keeps its LIFO slot. Turning it off needs a build with `--cfg tokio_unstable`. Tokio's alone.
    pub fn tokio_lifo_slot(mut self, value: bool) -> Self {
        self.tokio_lifo_slot = Some(value);
        self
    }

    /// Workers of native for [`TaskClass::Cpu`] tasks, beside the worker threads. Native's alone: other backends run
    /// such tasks with the rest.
    pub fn compute_workers(mut self, workers: usize) -> Self {
        self.compute_workers = Some(workers);
        self
    }

    /// How many of native's idle worker threads may run waiting [`TaskClass::Cpu`] tasks at once, fewer than all of
    /// them. Needs [`compute_workers`](Self::compute_workers).
    pub fn compute_lending(mut self, workers: usize) -> Self {
        self.compute_lending = Some(workers);
        self
    }

    /// Workers of native for [`TaskClass::Control`] tasks, which run nothing else, beside the worker threads. Native's
    /// alone: other backends run such tasks with the rest.
    pub fn control_workers(mut self, workers: usize) -> Self {
        self.control_workers = Some(workers);
        self
    }

    /// The most places [`RuntimeHandle::try_reserve`] has held at once: no limit unless set, here or by
    /// [`MAX_RESERVED_TASKS`]. It bounds the work that reserves a place, on every backend; `spawn` is neither counted
    /// nor refused.
    pub fn max_reserved_tasks(mut self, most: usize) -> Self {
        self.max_reserved_tasks = Some(most);
        self
    }

    /// The most jobs of [`RuntimeHandle::spawn_blocking`](RuntimeHandle::spawn_blocking) that run at once, each on a
    /// thread of its own, on every backend with threads: 64, or what [`MAX_BLOCKING_THREADS`] says. At least one.
    pub fn max_blocking_threads(mut self, most: usize) -> Self {
        self.blocking.max_threads = Some(most);
        self
    }

    /// The most blocking jobs that wait for a thread: 256, or what [`MAX_WAITING_BLOCKING_JOBS`] says. A job beyond
    /// those running and waiting is refused at once.
    pub fn max_waiting_blocking_jobs(mut self, most: usize) -> Self {
        self.blocking.max_waiting_jobs = Some(most);
        self
    }

    /// How long a blocking thread with no job is kept: 10 seconds, or what [`BLOCKING_IDLE_TIMEOUT_MS`] says.
    pub fn blocking_idle_timeout(mut self, idle: Duration) -> Self {
        self.blocking.idle_timeout = Some(idle);
        self
    }

    /// How long shutting the runtime down waits for running blocking jobs: 30 seconds, or what
    /// [`BLOCKING_SHUTDOWN_GRACE_MS`] says. Waiting ends then; a job cannot be stopped and goes on.
    pub fn blocking_shutdown_grace(mut self, grace: Duration) -> Self {
        self.blocking.shutdown_grace = Some(grace);
        self
    }

    /// The number of worker threads of a multi-thread runtime.
    pub fn worker_threads(mut self, workers: usize) -> Self {
        self.worker_threads = Some(workers);
        self
    }

    /// Runs tasks on the thread that drives the runtime, with no worker threads.
    pub fn current_thread(mut self) -> Self {
        self.current_thread = true;
        self
    }

    /// Starts the runtime. It fails where the backend or the scheduler asked for is not in this build, and where a
    /// setting does not apply.
    pub fn build(self) -> io::Result<Runtime> {
        let asked = match self.backend {
            Some(name) => Some(name),
            None => environment()?,
        };
        let name = choose(asked.as_deref(), &available())?;
        let (_, start) = BACKENDS
            .iter()
            .find(|(backend, _)| *backend == name)
            .expect("chosen from the backends listed");
        let profiled = self.profile.is_some();
        #[cfg(native_backend)]
        let profiled = profiled
            || self
                .native
                .is_some_and(|options| options.named_profile().is_some());
        // Unlike what else only native takes: whoever asks for a workload's settings must not silently run without them.
        if profiled && name != "native" {
            return Err(invalid(&format!(
                "a profile is native's, and this runtime runs on {name}"
            )));
        }
        // Read before a backend starts, so that a runtime that cannot be built starts no thread.
        let reserved = reserved_tasks(self.max_reserved_tasks)?;
        let workers = match (self.current_thread, self.worker_threads) {
            (true, Some(_)) => {
                return Err(invalid("a current-thread runtime has no worker threads"));
            }
            (true, None) => None,
            (false, Some(workers)) => Some(workers),
            (false, None) => default_workers()?,
        };
        #[cfg(tokio_backend)]
        let tokio = {
            let mut tokio = turul_rt_tokio::Options::new();
            if let Some(value) = self.tokio_event_interval {
                tokio = tokio.event_interval(value);
            }
            if let Some(value) = self.tokio_global_queue_interval {
                tokio = tokio.global_queue_interval(value);
            }
            if let Some(value) = self.tokio_busy_events {
                tokio = tokio.busy_events(value);
            }
            if let Some(value) = self.tokio_eager_driver_handoff {
                tokio = tokio.eager_driver_handoff(value);
            }
            if let Some(value) = self.tokio_lifo_slot {
                tokio = tokio.lifo_slot(value);
            }
            tokio
        };
        start(&Settings {
            workers,
            #[cfg(native_backend)]
            profile: self.profile,
            #[cfg(native_backend)]
            scheduler: self.scheduler,
            #[cfg(native_backend)]
            driver: self.driver,
            #[cfg(native_backend)]
            turn: self.turn,
            #[cfg(native_backend)]
            admit_shared: self.admit_shared,
            #[cfg(native_backend)]
            fresh_first: self.fresh_first,
            #[cfg(native_backend)]
            watch_period: self.watch_period,
            #[cfg(native_backend)]
            summon: self.summon,
            #[cfg(native_backend)]
            busy_events: self.busy_events,
            #[cfg(native_backend)]
            busy_wake: self.busy_wake,
            #[cfg(native_backend)]
            steal_half: self.steal_half,
            #[cfg(native_backend)]
            next_task_slot: self.next_task_slot,
            #[cfg(native_backend)]
            next_task_newest: self.next_task_newest,
            #[cfg(native_backend)]
            max_dns_lookups: self.max_dns_lookups,
            #[cfg(native_backend)]
            max_waiting_dns_lookups: self.max_waiting_dns_lookups,
            #[cfg(native_backend)]
            compute_workers: self.compute_workers,
            #[cfg(native_backend)]
            compute_lending: self.compute_lending,
            #[cfg(native_backend)]
            control_workers: self.control_workers,
            #[cfg(native_backend)]
            native: self.native,
            #[cfg(tokio_backend)]
            tokio,
            #[cfg(any(native_backend, tokio_backend))]
            blocking: self.blocking,
        })
        .map(|inner| Runtime(inner, reserved))
        .inspect(|runtime| {
            if let Some(most) = reserved {
                let set = runtime.handle().limit_reservations(most);
                debug_assert!(set, "a runtime just built has no limit");
            }
        })
    }
}

/// The limit on reserved tasks that code sets, else the one the variable sets, else none.
fn reserved_tasks(set_in_code: Option<usize>) -> io::Result<Option<usize>> {
    let most = match set_in_code {
        Some(most) => Some(most),
        None => match std::env::var(MAX_RESERVED_TASKS) {
            Ok(text) => Some(text.parse().map_err(|_| {
                invalid(&format!("{MAX_RESERVED_TASKS} is not a number: {text:?}"))
            })?),
            Err(std::env::VarError::NotPresent) => None,
            Err(error) => return Err(invalid(&format!("{MAX_RESERVED_TASKS}: {error}"))),
        },
    };
    if most == Some(0) {
        return Err(invalid(&format!(
            "the limit on reserved tasks ({MAX_RESERVED_TASKS} or max_reserved_tasks) is at least 1"
        )));
    }
    Ok(most)
}

/// What [`BACKEND`] names, if it is set.
fn environment() -> io::Result<Option<String>> {
    match std::env::var(BACKEND) {
        Ok(name) => Ok(Some(name)),
        Err(std::env::VarError::NotPresent) => Ok(None),
        Err(error) => Err(io::Error::new(io::ErrorKind::InvalidInput, error)),
    }
}

/// A runtime on the chosen backend. The type is the same whichever backends a build contains.
pub struct Runtime(Inner, Option<usize>);

/// Calls one method on whichever backend's runtime this is.
macro_rules! on_backend {
    ($self:ident, $runtime:ident => $call:expr) => {
        match $self.0 {
            #[cfg(native_backend)]
            Inner::Native(ref $runtime) => $call,
            #[cfg(tokio_backend)]
            Inner::Tokio(ref $runtime) => $call,
            #[cfg(target_arch = "wasm32")]
            Inner::Wasm(ref $runtime) => $call,
        }
    };
}

impl Runtime {
    /// Shuts the runtime down as dropping it does, waiting `grace` for running blocking jobs instead of the configured
    /// time. A job cannot be stopped: one still running after `grace` goes on. On Tokio `grace` bounds the whole
    /// shutdown, Tokio's own blocking work and the destructors of pending tasks included.
    #[cfg_attr(target_arch = "wasm32", allow(unused_variables))]
    pub fn shutdown_timeout(self, grace: Duration) {
        match self.0 {
            #[cfg(native_backend)]
            Inner::Native(runtime) => runtime.shutdown_timeout(grace),
            #[cfg(tokio_backend)]
            Inner::Tokio(runtime) => runtime.shutdown_timeout(grace),
            #[cfg(target_arch = "wasm32")]
            Inner::Wasm(_) => {}
        }
    }

    pub fn builder() -> Builder {
        Builder::default()
    }

    /// The handle tasks are spawned through.
    #[must_use]
    pub fn handle(&self) -> RuntimeHandle {
        on_backend!(self, runtime => runtime.handle())
    }

    /// Drives `future` on the calling thread until it completes, with this runtime current. A browser thread cannot
    /// wait, so there is none there.
    #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
    pub fn block_on<F: Future>(&self, future: F) -> F::Output {
        on_backend!(self, runtime => runtime.block_on(future))
    }

    fn kind(&self) -> Kind {
        match self.0 {
            #[cfg(native_backend)]
            Inner::Native(_) => Kind::Native,
            #[cfg(tokio_backend)]
            Inner::Tokio(_) => Kind::Tokio,
            #[cfg(target_arch = "wasm32")]
            Inner::Wasm(_) => Kind::Wasm,
        }
    }

    /// The name of the backend this runtime runs on.
    #[must_use]
    pub fn backend(&self) -> &'static str {
        match self.kind() {
            #[cfg(native_backend)]
            Kind::Native => "native",
            #[cfg(tokio_backend)]
            Kind::Tokio => "tokio",
            #[cfg(target_arch = "wasm32")]
            Kind::Wasm => "wasm",
        }
    }

    /// What this runtime runs with, by name: the backend, its settings after precedence and the limit on reserved
    /// tasks. For the evidence of a measurement; the names and values may change.
    #[doc(hidden)]
    #[must_use]
    pub fn settings(&self) -> Vec<(&'static str, String)> {
        let mut settings = vec![("backend", self.backend().to_owned())];
        match self.0 {
            #[cfg(native_backend)]
            Inner::Native(ref runtime) => settings.extend(runtime.settings()),
            #[cfg(tokio_backend)]
            Inner::Tokio(ref runtime) => settings.extend(runtime.settings()),
            #[cfg(target_arch = "wasm32")]
            Inner::Wasm(_) => {}
        }
        let reserved = self.1.map_or("none".to_owned(), |most| most.to_string());
        settings.push(("reserved_tasks", reserved));
        settings
    }

    /// Sockets of this runtime's backend, which belong to this runtime.
    #[must_use]
    pub fn net(&self) -> net::Net {
        net::Net::new(self.kind(), self.handle())
    }

    /// What the scheduler has done, for a measurement: empty where nothing is counted.
    #[doc(hidden)]
    #[must_use]
    pub fn counts(&self) -> Vec<(&'static str, u64)> {
        match self.0 {
            #[cfg(all(native_backend, feature = "counters"))]
            Inner::Native(ref runtime) => runtime.counts(),
            #[cfg(all(native_backend, not(feature = "counters")))]
            Inner::Native(_) => Vec::new(),
            #[cfg(tokio_backend)]
            Inner::Tokio(_) => Vec::new(),
            #[cfg(target_arch = "wasm32")]
            Inner::Wasm(_) => Vec::new(),
        }
    }

    /// How often the scheduler has woken a worker, for a measurement: `None` where it is not known.
    #[doc(hidden)]
    #[must_use]
    pub fn wake_ups(&self) -> Option<usize> {
        match self.0 {
            #[cfg(native_backend)]
            Inner::Native(ref runtime) => runtime.wake_ups(),
            #[cfg(tokio_backend)]
            Inner::Tokio(_) => None,
            #[cfg(target_arch = "wasm32")]
            Inner::Wasm(_) => None,
        }
    }
}

/// What `#[turul_rt::main]` calls. Not part of the interface.
#[doc(hidden)]
pub mod __private {
    use std::future::Future;

    use crate::Runtime;

    /// Runs the body of `main` to its end.
    #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
    #[allow(clippy::needless_pass_by_value)]
    pub fn run<F: Future>(runtime: Runtime, future: F) -> F::Output {
        runtime.block_on(future)
    }

    /// Starts the body of `main` and returns. The browser runs it afterwards, on a runtime kept for the page's life,
    /// so an error it returns is reported as one that nothing is left to take.
    #[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
    pub fn run<F>(runtime: Runtime, future: F) -> F::Output
    where
        F: Future + 'static,
        F::Output: Returned + 'static,
    {
        drop(
            runtime
                .handle()
                .spawn(async move { future.await.finished() }),
        );
        std::mem::forget(runtime);
        F::Output::started()
    }

    /// What a browser's `main` may return.
    #[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
    #[diagnostic::on_unimplemented(
        message = "a browser's `main` returns before its body has run, so it can return only `()` or `Result<(), _>`"
    )]
    pub trait Returned {
        /// What `main` hands back before its body has run.
        fn started() -> Self;
        /// What becomes of what the body returned.
        fn finished(self);
    }

    #[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
    impl Returned for () {
        fn started() {}
        fn finished(self) {}
    }

    #[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
    impl<E: std::fmt::Debug> Returned for Result<(), E> {
        fn started() -> Self {
            Ok(())
        }

        fn finished(self) {
            if let Err(error) = self {
                turul_rt_wasm::report_error(&format!("Error: {error:?}"));
            }
        }
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests;
