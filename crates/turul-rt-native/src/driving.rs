//! Which worker waits for a reactor's events, and how that duty passes on.
//!
//! One worker at a time drives: it waits for the events and wakes what they name. Others with nothing to run stand by.
//! Whoever lets go of the reactor without being about to wait in it again (a driver that leaves to run work of its own,
//! or a busy worker that only looked) sees to it that a worker drives while one stands by. On a watched reactor the
//! watcher does that, summoning one once nobody has looked for one or two of its periods, and the driver summons one at
//! once only when its turn woke several tasks. Elsewhere one is summoned at once. A summoned worker that turns out to have work of
//! its own passes the summons on.

use std::future::Future;
use std::io;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::pin::pin;
use std::sync::{Arc, OnceLock, PoisonError};
use std::task::{Context, Poll, Wake, Waker};
use std::time::Duration;

#[cfg(readiness_model)]
use loom::sync::atomic::{AtomicBool, AtomicUsize, Ordering, fence};
#[cfg(readiness_model)]
use loom::sync::{Mutex, MutexGuard};
#[cfg(readiness_model)]
pub(crate) use loom::thread::JoinHandle;
#[cfg(not(readiness_model))]
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering, fence};
#[cfg(not(readiness_model))]
use std::sync::{Mutex, MutexGuard};
#[cfg(not(readiness_model))]
pub(crate) use std::thread::JoinHandle;

use self::held::{Guard, Held};
use self::parker::Parker;

/// What one thread at a time holds, and another finds taken rather than waiting for it.
#[cfg(not(readiness_model))]
mod held {
    use std::sync::{Mutex, MutexGuard, TryLockError};

    pub(super) type Guard<'a, T> = MutexGuard<'a, T>;

    pub(super) struct Held<T>(Mutex<T>);

    impl<T> Held<T> {
        pub(super) fn new(value: T) -> Self {
            Self(Mutex::new(value))
        }

        pub(super) fn try_hold(&self) -> Option<Guard<'_, T>> {
            match self.0.try_lock() {
                Ok(held) => Some(held),
                Err(TryLockError::Poisoned(poisoned)) => Some(poisoned.into_inner()),
                Err(TryLockError::WouldBlock) => None,
            }
        }
    }
}

/// The same for loom, whose `try_lock` waits when another thread takes the mutex as it is called. A flag says who holds
/// it, taken and given back as a mutex is.
#[cfg(readiness_model)]
mod held {
    use std::ops::{Deref, DerefMut};
    use std::sync::PoisonError;

    use loom::sync::atomic::{AtomicBool, Ordering};
    use loom::sync::{Mutex, MutexGuard};

    pub(super) struct Held<T> {
        taken: AtomicBool,
        value: Mutex<T>,
    }

    pub(super) struct Guard<'a, T> {
        /// Given back before the flag is cleared.
        value: Option<MutexGuard<'a, T>>,
        taken: &'a AtomicBool,
    }

    impl<T> Held<T> {
        pub(super) fn new(value: T) -> Self {
            Self {
                taken: AtomicBool::new(false),
                value: Mutex::new(value),
            }
        }

        pub(super) fn try_hold(&self) -> Option<Guard<'_, T>> {
            self.taken
                .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
                .ok()?;
            Some(Guard {
                value: Some(self.value.lock().unwrap_or_else(PoisonError::into_inner)),
                taken: &self.taken,
            })
        }
    }

    impl<T> Deref for Guard<'_, T> {
        type Target = T;

        fn deref(&self) -> &T {
            self.value.as_ref().expect("held")
        }
    }

    impl<T> DerefMut for Guard<'_, T> {
        fn deref_mut(&mut self) -> &mut T {
            self.value.as_mut().expect("held")
        }
    }

    impl<T> Drop for Guard<'_, T> {
        fn drop(&mut self) {
            self.value = None;
            self.taken.store(false, Ordering::Release);
        }
    }
}

/// Waking a thread that waits for it, with a wake-up that comes early kept for the next wait.
#[cfg(not(readiness_model))]
mod parker {
    use std::io;
    use std::thread::{self, JoinHandle, Thread};

    pub(super) struct Parker(Thread);

    impl Parker {
        pub(super) fn current() -> Self {
            Self(thread::current())
        }

        /// Waits, on the thread this is the parker of; it may return with no wake-up.
        pub(super) fn park(&self) {
            thread::park();
        }

        /// [`Parker::park`] for at most `timeout`.
        pub(super) fn park_timeout(&self, timeout: std::time::Duration) {
            thread::park_timeout(timeout);
        }

        pub(super) fn unpark(&self) {
            self.0.unpark();
        }
    }

    /// Starts a thread that runs `run` with its own parker.
    #[allow(clippy::disallowed_methods)]
    pub(super) fn spawn(
        name: &str,
        run: impl FnOnce(&Parker) + Send + 'static,
    ) -> io::Result<(Parker, JoinHandle<()>)> {
        let thread = thread::Builder::new()
            .name(name.to_owned())
            .spawn(move || run(&Parker::current()))?;
        Ok((Parker(thread.thread().clone()), thread))
    }
}

/// The same on loom, whose `unpark` also makes a thread runnable that waits for a lock, which it then cannot take.
#[cfg(readiness_model)]
mod parker {
    use std::io;
    use std::sync::{Arc, PoisonError};

    use loom::sync::{Condvar, Mutex};
    use loom::thread::{self, JoinHandle};

    #[derive(Clone)]
    pub(super) struct Parker(Arc<(Mutex<bool>, Condvar)>);

    impl Parker {
        pub(super) fn current() -> Self {
            Self(Arc::new((Mutex::new(false), Condvar::new())))
        }

        pub(super) fn park(&self) {
            let (token, given) = &*self.0;
            let mut token = token.lock().unwrap_or_else(PoisonError::into_inner);
            while !*token {
                token = given.wait(token).unwrap_or_else(PoisonError::into_inner);
            }
            *token = false;
        }

        pub(super) fn unpark(&self) {
            let (token, given) = &*self.0;
            *token.lock().unwrap_or_else(PoisonError::into_inner) = true;
            given.notify_one();
        }
    }

    #[allow(clippy::unnecessary_wraps)]
    pub(super) fn spawn(
        _name: &str,
        run: impl FnOnce(&Parker) + 'static,
    ) -> io::Result<(Parker, JoinHandle<()>)> {
        let parker = Parker::current();
        let own = parker.clone();
        Ok((parker, thread::spawn(move || run(&own))))
    }
}

/// Which turns of a watched reactor's driver summon another worker to drive, when it leaves with work of its own.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum Summon {
    /// None: the watcher sees to it.
    Never,
    /// Those that woke two tasks or more.
    #[default]
    Several,
    /// Those that woke any task.
    Any,
}

impl Summon {
    /// The names in the order of the variants, as the environment variable spells them.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Never => "never",
            Self::Several => "several",
            Self::Any => "any",
        }
    }

    /// The choice called `name`.
    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        [Self::Never, Self::Several, Self::Any]
            .into_iter()
            .find(|summon| summon.name() == name)
    }

    /// Whether a turn that woke `woken` tasks summons.
    pub(crate) fn after(self, woken: usize) -> bool {
        match self {
            Self::Never => false,
            Self::Several => woken >= 2,
            Self::Any => woken >= 1,
        }
    }
}

/// How a watched reactor's drivers and watcher behave.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Tuning {
    /// The watcher's period. While a worker stands by and none drives, the sockets wait at most about two of these for
    /// a look.
    pub(crate) watch_period: Duration,
    /// Which turns have a driver that leaves with work of its own summon another worker to drive at once, instead of
    /// leaving that to the watcher.
    pub(crate) summon: Summon,
    /// The most events a look that does not wait takes; with none, as many as a wait does. The rest stay with the
    /// system for the next look or wait.
    pub(crate) busy_events: Option<usize>,
    /// Whether a full bounded look wakes a worker that stands by.
    pub(crate) busy_wake: bool,
    /// Whether the driver's worker keeps only the first task a turn wakes, and puts the rest on the shared queue.
    pub(crate) share_woken: bool,
}

impl Default for Tuning {
    fn default() -> Self {
        Self {
            watch_period: Duration::from_millis(1),
            summon: Summon::default(),
            busy_events: None,
            busy_wake: true,
            share_woken: false,
        }
    }
}

/// Between two looks of the watcher. It ends early once `stopped` is set and the watcher unparked, however long the
/// period.
#[cfg(not(readiness_model))]
#[allow(clippy::disallowed_methods)]
fn pause(own: &Parker, period: Duration, stopped: &AtomicBool) {
    let start = std::time::Instant::now();
    while !stopped.load(Ordering::SeqCst) {
        match period.checked_sub(start.elapsed()) {
            Some(left) if !left.is_zero() => own.park_timeout(left),
            _ => return,
        }
    }
}

#[cfg(readiness_model)]
fn pause(_: &Parker, _: Duration, _: &AtomicBool) {
    loom::thread::yield_now();
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Wakes each in turn. One that panics has reported it, and the rest are still to be woken.
fn wake_all(wake: &mut Vec<Waker>) {
    for waker in wake.drain(..) {
        let _ = catch_unwind(AssertUnwindSafe(|| waker.wake()));
    }
}

/// What a driver or the watcher did, counted when the `counters` feature is on, for measuring wake-ups. Without the
/// feature nothing is stored and counting is empty.
#[derive(Clone, Copy)]
pub(crate) enum Did {
    /// A worker with work of its own looked at the reactor without waiting.
    Looked,
    /// A worker with nothing to run waited in the reactor.
    Waited,
    /// Such a wait ended with nobody to wake.
    WaitedForNothing,
    /// A look or a wait woke a task.
    WokeTask,
    /// A worker stood by, parked, while another held the reactor.
    Parked,
    /// A wake-up unparked a worker that stood by.
    Unparked,
    /// A wake-up interrupted a worker waiting in the reactor.
    Interrupted,
    /// A worker that stood by was summoned to drive.
    Summoned,
    /// A driver let go of the reactor to run its own work.
    Released,
    /// The watcher's period ran out.
    Watched,
}

#[cfg(feature = "counters")]
const DID: [&str; 10] = [
    "reactor_looks",
    "reactor_waits",
    "reactor_empty_waits",
    "reactor_woken",
    "standby_parks",
    "standby_unparks",
    "reactor_interrupts",
    "drivers_summoned",
    "reactor_releases",
    "watcher_periods",
];

/// Where a reactor's events come from.
pub(crate) trait Source: Send + Sync + 'static {
    /// What only the worker that holds the reactor touches.
    type Polled: Send + 'static;

    /// Waits up to `timeout` for events, records them and collects in `wake` whoever waited for them. Returns whether
    /// it took as many as a bound allowed, so that more may wait.
    fn turn(
        &self,
        polled: &mut Self::Polled,
        timeout: Option<Duration>,
        wake: &mut Vec<Waker>,
    ) -> bool;

    /// No more events will come: nobody is to drive.
    fn failed(&self) -> bool;

    /// Ends the wait of the turn in progress, or of the next one.
    fn interrupt(&self);
}

pub(crate) struct Driving<S: Source> {
    source: S,
    polled: Held<S::Polled>,
    /// Workers that wait while another holds the reactor.
    standby: Mutex<Vec<Arc<Signal<S>>>>,
    /// Turns taken so far, by which the watcher sees that nobody has looked for a while.
    turns: AtomicUsize,
    watched: bool,
    tuning: Tuning,
    /// The watching thread's, once it has started.
    watcher: OnceLock<Parker>,
    /// The watcher has something to look after.
    watching: AtomicBool,
    stopped: AtomicBool,
    #[cfg(feature = "counters")]
    did: [std::sync::atomic::AtomicU64; DID.len()],
}

impl<S: Source> Driving<S> {
    /// `watched` says that [`Driving::watch`] will be called, and that fewer workers are to be summoned.
    pub(crate) fn new(source: S, polled: S::Polled, watched: bool, tuning: Tuning) -> Arc<Self> {
        Arc::new(Self {
            source,
            polled: Held::new(polled),
            standby: Mutex::new(Vec::new()),
            turns: AtomicUsize::new(0),
            watched,
            tuning,
            watcher: OnceLock::new(),
            watching: AtomicBool::new(false),
            stopped: AtomicBool::new(false),
            #[cfg(feature = "counters")]
            did: Default::default(),
        })
    }

    pub(crate) fn source(&self) -> &S {
        &self.source
    }

    #[inline]
    #[cfg_attr(not(feature = "counters"), allow(clippy::unused_self))]
    fn count(&self, did: Did, times: usize) {
        #[cfg(feature = "counters")]
        self.did[did as usize].fetch_add(times as u64, std::sync::atomic::Ordering::Relaxed);
        #[cfg(not(feature = "counters"))]
        let _ = (did, times);
    }

    /// The name of each count with its total.
    #[cfg(feature = "counters")]
    pub(crate) fn counts(&self) -> impl Iterator<Item = (&'static str, u64)> {
        DID.iter()
            .zip(&self.did)
            .map(|(name, count)| (*name, count.load(std::sync::atomic::Ordering::Relaxed)))
    }

    /// Starts the watcher of a watched reactor. It runs until [`Driving::stop`] is called.
    pub(crate) fn watch(self: &Arc<Self>) -> io::Result<JoinHandle<()>> {
        let watched = Arc::clone(self);
        let (parker, watcher) = parker::spawn("turul-rt-native-watch", move |own| {
            watched.keep_watch(own);
        })?;
        let _ = self.watcher.set(parker);
        Ok(watcher)
    }

    /// Sleeps while there is nothing to look after.
    fn keep_watch(&self, own: &Parker) {
        let mut seen = 0;
        while !self.stopped.load(Ordering::SeqCst) {
            if !self.watching.load(Ordering::SeqCst) {
                own.park();
                continue;
            }
            pause(own, self.tuning.watch_period, &self.stopped);
            let turns = self.turns.load(Ordering::Relaxed);
            self.count(Did::Watched, 1);
            if turns == seen {
                self.look_for_a_driver();
            }
            seen = turns;
        }
    }

    /// Ends the watcher.
    pub(crate) fn stop(&self) {
        self.stopped.store(true, Ordering::SeqCst);
        if let Some(watcher) = self.watcher.get() {
            watcher.unpark();
        }
    }

    /// Stops watching if the reactor is held: by a driver, or by one that will say when it lets go. Otherwise summons a
    /// worker, if one stands by.
    fn look_for_a_driver(&self) {
        self.watching.store(false, Ordering::SeqCst);
        // Whoever lets go from here on is seen below, or sees that the watch has ended and starts it again.
        fence(Ordering::SeqCst);
        if self.try_polled().is_none() {
            return;
        }
        if !lock(&self.standby).is_empty() {
            self.watching.store(true, Ordering::SeqCst);
            self.summon();
        }
    }

    /// Wakes one worker that stands by to drive, if any does.
    fn summon(&self) {
        let summoned = {
            let mut standby = lock(&self.standby);
            let next = standby.pop();
            // Marked under the lock, so that a worker that has since left the list sees it.
            if let Some(next) = &next {
                next.summoned.store(true, Ordering::SeqCst);
            }
            next
        };
        if let Some(next) = summoned {
            self.count(Did::Summoned, 1);
            next.parker.unpark();
        }
    }

    /// Whether a worker that looked, and goes back to its tasks, wakes one that stands by; `more` says that a bounded
    /// look came back full.
    pub(crate) fn wakes_after_look(&self, more: bool) -> bool {
        !self.watched || (more && self.tuning.busy_wake && self.tuning.summon != Summon::Never)
    }

    /// The reactor was let go of by a worker that will not wait in it next. `summon` says that another should at once.
    fn let_go(&self, summon: bool) {
        self.count(Did::Released, 1);
        if summon {
            self.summon();
        }
        if !self.watched {
            return;
        }
        // Pairs with the watcher's look.
        fence(Ordering::SeqCst);
        if !self.watching.load(Ordering::SeqCst)
            && !self.watching.swap(true, Ordering::SeqCst)
            && let Some(watcher) = self.watcher.get()
        {
            watcher.unpark();
        }
    }

    fn try_polled(&self) -> Option<Guard<'_, S::Polled>> {
        if self.source.failed() {
            return None;
        }
        self.polled.try_hold()
    }

    fn turn(
        &self,
        polled: &mut S::Polled,
        timeout: Option<Duration>,
        wake: &mut Vec<Waker>,
    ) -> bool {
        self.turns.fetch_add(1, Ordering::Relaxed);
        self.source.turn(polled, timeout, wake)
    }

    fn leave_standby(&self, signal: &Arc<Signal<S>>) {
        lock(&self.standby).retain(|waiting| !Arc::ptr_eq(waiting, signal));
    }

    fn wake_woken(&self, wake: &mut Vec<Waker>) {
        if self.tuning.share_woken {
            turul_rt_executor::keeping_first(|| wake_all(wake));
        } else {
            wake_all(wake);
        }
    }

    /// Looks without waiting, so that workers with work to run do not starve the sockets.
    fn look(&self, wake: &mut Vec<Waker>) {
        let Some(mut polled) = self.try_polled() else {
            return;
        };
        let more = self.turn(&mut polled, Some(Duration::ZERO), wake);
        drop(polled);
        self.count(Did::Looked, 1);
        self.count(Did::WokeTask, wake.len());
        self.wake_woken(wake);
        // What a bounded look left is for a worker that stands by, if any does.
        self.let_go(self.wakes_after_look(more));
    }

    /// Returns once `signal` is notified, driving meanwhile if no other worker does.
    fn idle(&self, signal: &Arc<Signal<S>>, wake: &mut Vec<Waker>) {
        loop {
            // Listed before the look at the reactor, so that whoever lets go after that look finds this worker.
            lock(&self.standby).push(signal.clone());
            let Some(mut polled) = self.try_polled() else {
                if signal.change(RUNNING, PARKED) {
                    while signal.state.load(Ordering::SeqCst) == PARKED
                        && !signal.summoned.load(Ordering::SeqCst)
                    {
                        self.count(Did::Parked, 1);
                        signal.parker.park();
                    }
                    signal.change(PARKED, RUNNING);
                }
                self.leave_standby(signal);
                let summoned = signal.summoned.swap(false, Ordering::SeqCst);
                if signal.state.load(Ordering::SeqCst) != NOTIFIED {
                    continue;
                }
                if summoned {
                    // It has work of its own, so another is to drive.
                    self.summon();
                }
                return;
            };
            self.leave_standby(signal);
            // Driving, which is all a summons asks. One that turns out to leave again passes it on.
            let summoned = signal.summoned.swap(false, Ordering::SeqCst);
            if signal.change(RUNNING, DRIVING) {
                // A wait takes all it can hold.
                self.turn(&mut polled, None, wake);
                self.count(Did::Waited, 1);
                self.count(Did::WaitedForNothing, usize::from(wake.is_empty()));
                // Not waiting any more, so that the wake-ups below need no interrupt.
                signal.change(DRIVING, RUNNING);
            }
            drop(polled);
            let woken = wake.len();
            self.count(Did::WokeTask, woken);
            self.wake_woken(wake);
            // With nothing of its own to run, it drives again.
            if signal.state.load(Ordering::SeqCst) == NOTIFIED {
                self.let_go(!self.watched || self.tuning.summon.after(woken) || summoned);
                return;
            }
        }
    }

    #[cfg(all(test, not(readiness_model)))]
    pub(crate) fn look_once(&self, wake: &mut Vec<Waker>) -> bool {
        let mut polled = self.try_polled().expect("not held");
        self.turn(&mut polled, Some(Duration::ZERO), wake)
    }

    #[cfg(all(test, not(readiness_model)))]
    pub(crate) fn turns_taken(&self) -> usize {
        self.turns.load(Ordering::SeqCst)
    }

    #[cfg(all(test, not(readiness_model)))]
    pub(crate) fn standing_by(&self) -> usize {
        lock(&self.standby).len()
    }
}

/// The worker is polling its future, which has not been woken since the poll began, or is about to wait.
const RUNNING: usize = 0;
const NOTIFIED: usize = 1;
const PARKED: usize = 2;
/// The worker waits, or is about to, in the reactor.
const DRIVING: usize = 3;

/// What wakes one worker.
struct Signal<S: Source> {
    state: AtomicUsize,
    /// Another asks this worker to drive.
    summoned: AtomicBool,
    parker: Parker,
    driving: Arc<Driving<S>>,
}

impl<S: Source> Signal<S> {
    fn change(&self, from: usize, to: usize) -> bool {
        self.state
            .compare_exchange(from, to, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
    }
}

impl<S: Source> Wake for Signal<S> {
    fn wake(self: Arc<Self>) {
        self.wake_by_ref();
    }

    fn wake_by_ref(self: &Arc<Self>) {
        match self.state.swap(NOTIFIED, Ordering::SeqCst) {
            PARKED => {
                self.driving.count(Did::Unparked, 1);
                self.parker.unpark();
            }
            DRIVING => {
                self.driving.count(Did::Interrupted, 1);
                self.driving.source.interrupt();
            }
            _ => {}
        }
    }
}

/// Drives `future` to completion on this worker thread, serving `driving`'s events while it has nothing to run.
pub(crate) fn block_on<S: Source, F: Future>(driving: &Arc<Driving<S>>, future: F) -> F::Output {
    let signal = Arc::new(Signal {
        state: AtomicUsize::new(RUNNING),
        summoned: AtomicBool::new(false),
        parker: Parker::current(),
        driving: Arc::clone(driving),
    });
    let waker = Waker::from(Arc::clone(&signal));
    let mut cx = Context::from_waker(&waker);
    let mut future = pin!(future);
    let mut wake = Vec::new();
    loop {
        // Read as well as written, so that the poll sees what a wake-up being cleared came with.
        signal.state.swap(RUNNING, Ordering::SeqCst);
        if let Poll::Ready(value) = future.as_mut().poll(&mut cx) {
            return value;
        }
        if signal.state.load(Ordering::SeqCst) == NOTIFIED {
            driving.look(&mut wake);
        } else {
            driving.idle(&signal, &mut wake);
        }
    }
}

#[cfg(all(test, not(readiness_model)))]
mod tests {
    use std::task::Wake;

    use super::*;

    struct Panics;

    impl Wake for Panics {
        fn wake(self: Arc<Self>) {
            panic!("a waker that panics");
        }
    }

    #[derive(Default)]
    struct Woken(AtomicBool);

    impl Wake for Woken {
        fn wake(self: Arc<Self>) {
            self.0.store(true, Ordering::SeqCst);
        }
    }

    #[test]
    fn a_waker_that_panics_leaves_the_others_to_be_woken() {
        let woken = Arc::new(Woken::default());
        let mut wake = vec![
            Waker::from(Arc::new(Panics)),
            Waker::from(Arc::clone(&woken)),
        ];
        wake_all(&mut wake);
        assert!(woken.0.load(Ordering::SeqCst));
    }
}

#[cfg(all(test, readiness_model))]
mod model {
    use std::future::poll_fn;

    use loom::sync::Condvar;
    use loom::thread;

    use super::*;

    /// Events and the interrupt, as a condition the driver waits on.
    struct Events {
        inbox: Mutex<Inbox>,
        arrived: Condvar,
    }

    #[derive(Default)]
    struct Inbox {
        events: Vec<Waker>,
        interrupted: bool,
    }

    impl Events {
        fn new() -> Self {
            Self {
                inbox: Mutex::new(Inbox::default()),
                arrived: Condvar::new(),
            }
        }

        fn arrive(&self, waker: Waker) {
            lock(&self.inbox).events.push(waker);
            // All, since loom may still list a waiter it has already woken.
            self.arrived.notify_all();
        }
    }

    impl Source for Events {
        type Polled = ();

        fn turn(&self, (): &mut (), timeout: Option<Duration>, wake: &mut Vec<Waker>) -> bool {
            let mut inbox = lock(&self.inbox);
            while timeout.is_none() && inbox.events.is_empty() && !inbox.interrupted {
                inbox = self
                    .arrived
                    .wait(inbox)
                    .unwrap_or_else(PoisonError::into_inner);
            }
            inbox.interrupted = false;
            wake.append(&mut inbox.events);
            false
        }

        fn failed(&self) -> bool {
            false
        }

        fn interrupt(&self) {
            lock(&self.inbox).interrupted = true;
            // All, since loom may still list a waiter it has already woken.
            self.arrived.notify_all();
        }
    }

    /// A value one thread waits for and another brings.
    struct Once<T> {
        value: Mutex<Option<T>>,
        set: Condvar,
    }

    impl<T: Clone> Once<T> {
        fn new() -> std::sync::Arc<Self> {
            std::sync::Arc::new(Self {
                value: Mutex::new(None),
                set: Condvar::new(),
            })
        }

        fn put(&self, value: T) {
            *lock(&self.value) = Some(value);
            self.set.notify_all();
        }

        fn get(&self) -> T {
            let mut value = lock(&self.value);
            loop {
                if let Some(value) = &*value {
                    return value.clone();
                }
                value = self.set.wait(value).unwrap_or_else(PoisonError::into_inner);
            }
        }
    }

    /// An event's waiter: it says that the event was seen.
    impl Wake for Once<()> {
        fn wake(self: std::sync::Arc<Self>) {
            self.put(());
        }
    }

    type Worker = (JoinHandle<()>, std::sync::Arc<Once<Waker>>);

    /// A worker that waits to be woken once, then computes until `until` is there, and ends.
    fn worker(driving: &Arc<Driving<Events>>, until: std::sync::Arc<Once<()>>) -> Worker {
        let (driving, waker) = (Arc::clone(driving), Once::new());
        let handed = std::sync::Arc::clone(&waker);
        let thread = thread::spawn(move || {
            let mut waiting = false;
            block_on(
                &driving,
                poll_fn(move |cx| {
                    if !waiting {
                        waiting = true;
                        handed.put(cx.waker().clone());
                        return Poll::Pending;
                    }
                    until.get();
                    Poll::Ready(())
                }),
            );
        });
        (thread, waker)
    }

    fn done() -> std::sync::Arc<Once<()>> {
        let done = Once::new();
        done.put(());
        done
    }

    /// `busy` workers are woken for work of their own, which lasts until an event has been seen; the event arrives, and
    /// one more worker, never woken, stands by. The event is seen in every interleaving: where it was not, loom would
    /// report every thread blocked or, with a watcher still looking, a run that does not end.
    fn an_event_is_seen_while_workers_compute(busy: usize, watched: bool) {
        let driving = Driving::new(Events::new(), (), watched, Tuning::default());
        let watcher = watched.then(|| driving.watch().expect("starts"));
        let seen = Once::new();
        let computing: Vec<Worker> = (0..busy)
            .map(|_| worker(&driving, std::sync::Arc::clone(&seen)))
            .collect();
        let (idle, idle_waker) = worker(&driving, done());
        for (_, waker) in &computing {
            waker.get().wake();
        }
        driving
            .source()
            .arrive(Waker::from(std::sync::Arc::clone(&seen)));
        for (thread, _) in computing {
            thread.join().expect("a worker");
        }
        idle_waker.get().wake();
        idle.join().expect("the idle worker");
        driving.stop();
        if let Some(watcher) = watcher {
            watcher.join().expect("the watcher");
        }
    }

    fn explore(preemptions: usize, model: impl Fn() + Sync + Send + 'static) {
        let mut builder = loom::model::Builder::new();
        builder.preemption_bound = Some(preemptions);
        builder.check(model);
    }

    #[test]
    fn the_sockets_are_served_while_the_driver_computes() {
        explore(3, || an_event_is_seen_while_workers_compute(1, false));
    }

    #[test]
    fn the_sockets_are_served_while_a_watched_driver_computes() {
        explore(2, || an_event_is_seen_while_workers_compute(1, true));
    }

    #[test]
    fn a_summoned_worker_with_work_of_its_own_passes_the_summons_on() {
        explore(2, || an_event_is_seen_while_workers_compute(2, false));
    }

    #[test]
    fn a_watched_reactor_is_served_while_two_workers_compute() {
        explore(1, || an_event_is_seen_while_workers_compute(2, true));
    }

    /// Two threads wake two workers, which drive, stand by or park as they do; each ends once it has heard both, and
    /// the watcher ends when stopped.
    fn every_wake_up_arrives_and_all_end(watched: bool) {
        let driving = Driving::new(Events::new(), (), watched, Tuning::default());
        let watcher = watched.then(|| driving.watch().expect("starts"));
        let heard = std::sync::Arc::new([AtomicBool::new(false), AtomicBool::new(false)]);
        let workers: Vec<Worker> = (0..2)
            .map(|_| {
                let (driving, heard, waker) = (Arc::clone(&driving), heard.clone(), Once::new());
                let handed = std::sync::Arc::clone(&waker);
                let thread = thread::spawn(move || {
                    block_on(
                        &driving,
                        poll_fn(move |cx| {
                            handed.put(cx.waker().clone());
                            let both = heard.iter().all(|flag| flag.load(Ordering::Acquire));
                            if both { Poll::Ready(()) } else { Poll::Pending }
                        }),
                    );
                });
                (thread, waker)
            })
            .collect();
        let wakers: Vec<Waker> = workers.iter().map(|(_, waker)| waker.get()).collect();
        let tell = |flag: usize, wakers: &[Waker]| {
            heard[flag].store(true, Ordering::Release);
            wakers.iter().for_each(Waker::wake_by_ref);
        };
        let other = {
            let (heard, wakers) = (heard.clone(), wakers.clone());
            thread::spawn(move || {
                heard[1].store(true, Ordering::Release);
                wakers.iter().for_each(Waker::wake_by_ref);
            })
        };
        tell(0, &wakers);
        other.join().expect("the other notifier");
        for (thread, _) in workers {
            thread.join().expect("a worker");
        }
        driving.stop();
        if let Some(watcher) = watcher {
            watcher.join().expect("the watcher");
        }
    }

    #[test]
    fn wake_ups_from_two_threads_are_not_lost() {
        explore(2, || every_wake_up_arrives_and_all_end(false));
    }

    #[test]
    fn wake_ups_from_two_threads_are_not_lost_on_a_watched_reactor() {
        explore(1, || every_wake_up_arrives_and_all_end(true));
    }
}
