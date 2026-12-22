//! A socket reactor on `mio`, edge-triggered, that the runtime's idle workers drive in turn. Timers stay with
//! `async-io`, whose own thread serves them while no worker waits in its reactor.

use std::collections::HashMap;
use std::future::Future;
use std::io::{self, Read, Write};
use std::pin::pin;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, TryLockError};
use std::task::{Context, Poll, Wake, Waker, ready};
use std::thread::{self, Thread};
use std::time::Duration;

use mio::event::Source;
use mio::{Events, Interest, Registry, Token};

use crate::readiness::Readiness;

/// The token of the waker that interrupts a driver's wait; sockets count from one.
const INTERRUPT: Token = Token(0);
const EVENTS_PER_TURN: usize = 1024;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

struct Socket {
    read: Readiness,
    write: Readiness,
}

/// What only the driving worker touches.
struct Polled {
    poll: mio::Poll,
    events: Events,
}

pub(crate) struct Reactor {
    polled: Mutex<Polled>,
    registry: Registry,
    interrupt: mio::Waker,
    sockets: Mutex<HashMap<usize, Arc<Socket>>>,
    /// Never reused, so that an event fetched for a socket since dropped finds no other.
    next: AtomicUsize,
    /// Workers that wait while another drives; one takes over when the driver leaves with work of its own.
    standby: Mutex<Vec<Arc<Signal>>>,
    /// Turns taken so far, by which a watcher sees that no worker has looked at the sockets for a while.
    turns: AtomicUsize,
    /// The thread that watches, where there is one, and whether it has anything to watch for.
    watcher: OnceLock<thread::Thread>,
    watching: AtomicBool,
}

/// The longest the sockets wait for a look while the worker that drives is away and another is free, about twice over.
const WATCH: Duration = Duration::from_millis(1);

impl Reactor {
    pub(crate) fn new() -> io::Result<Arc<Self>> {
        let poll = mio::Poll::new()?;
        let registry = poll.registry().try_clone()?;
        let interrupt = mio::Waker::new(&registry, INTERRUPT)?;
        Ok(Arc::new(Self {
            polled: Mutex::new(Polled {
                poll,
                events: Events::with_capacity(EVENTS_PER_TURN),
            }),
            registry,
            interrupt,
            sockets: Mutex::default(),
            next: AtomicUsize::new(1),
            standby: Mutex::default(),
            turns: AtomicUsize::new(0),
            watcher: OnceLock::new(),
            watching: AtomicBool::new(false),
        }))
    }

    /// Starts a thread that wakes a waiting worker to drive when none has for a while, for a reactor whose driver does
    /// not hand over each time it leaves. It sleeps while a worker waits in the reactor or none is free to take over,
    /// and ends once the reactor is gone.
    #[allow(clippy::disallowed_methods)]
    pub(crate) fn watch(self: &Arc<Self>) -> io::Result<()> {
        let watched = Arc::downgrade(self);
        let watcher = thread::Builder::new()
            .name("turul-rt-native-watch".into())
            .spawn(move || {
                let mut seen = 0;
                loop {
                    match watched.upgrade() {
                        None => return,
                        Some(reactor) if reactor.watching.load(Ordering::SeqCst) => {}
                        // The reactor is not held while parked, so that it can be dropped, which unparks.
                        Some(_) => {
                            thread::park();
                            continue;
                        }
                    }
                    thread::sleep(WATCH);
                    let Some(reactor) = watched.upgrade() else {
                        return;
                    };
                    let turns = reactor.turns.load(Ordering::Relaxed);
                    if turns == seen {
                        reactor.look_for_the_driver();
                    }
                    seen = turns;
                }
            })?;
        let _ = self.watcher.set(watcher.thread().clone());
        Ok(())
    }

    /// Stops watching if a worker drives, which may wait any length of time without a turn. Otherwise wakes one to.
    fn look_for_the_driver(&self) {
        self.watching.store(false, Ordering::SeqCst);
        // A driver that leaves from here on starts the watch again, and one that left before has let go of this lock.
        if self.try_polled().is_none() {
            return;
        }
        let next = lock(&self.standby).pop();
        if let Some(next) = next {
            self.watching.store(true, Ordering::SeqCst);
            next.wake_by_ref();
        }
    }

    /// A worker has stopped driving and woke no other to.
    fn left_undriven(&self) {
        if let Some(watcher) = self.watcher.get()
            && !self.watching.swap(true, Ordering::SeqCst)
        {
            watcher.unpark();
        }
    }

    pub(crate) fn register<S: Source>(
        self: &Arc<Self>,
        mut io: S,
        interest: Interest,
    ) -> io::Result<Registered<S>> {
        let key = self.next.fetch_add(1, Ordering::Relaxed);
        let socket = Arc::new(Socket {
            read: Readiness::new(),
            write: Readiness::new(),
        });
        // Listed before it is registered, so that its first event finds it.
        lock(&self.sockets).insert(key, socket.clone());
        let registered = self.registry.register(&mut io, Token(key), interest);
        let registered_io = Registered {
            io,
            socket,
            key,
            reactor: self.clone(),
        };
        registered.map(|()| registered_io)
    }

    /// Waits up to `timeout` for events, records them and collects in `wake` whoever waited for them.
    fn turn(&self, polled: &mut Polled, timeout: Option<Duration>, wake: &mut Vec<Waker>) {
        self.turns.fetch_add(1, Ordering::Relaxed);
        // An interrupted wait is taken up again by the caller's next turn.
        if polled.poll.poll(&mut polled.events, timeout).is_err() {
            return;
        }
        let sockets = lock(&self.sockets);
        for event in &polled.events {
            let Some(socket) = sockets.get(&event.token().0) else {
                continue;
            };
            let failed = event.is_error();
            if event.is_readable() || event.is_read_closed() || failed {
                socket.read.event(event.is_read_closed() || failed, wake);
            }
            if event.is_writable() || event.is_write_closed() || failed {
                socket.write.event(event.is_write_closed() || failed, wake);
            }
        }
    }

    fn try_polled(&self) -> Option<MutexGuard<'_, Polled>> {
        match self.polled.try_lock() {
            Ok(polled) => Some(polled),
            Err(TryLockError::Poisoned(poisoned)) => Some(poisoned.into_inner()),
            Err(TryLockError::WouldBlock) => None,
        }
    }

    fn leave_standby(&self, signal: &Arc<Signal>) {
        lock(&self.standby).retain(|waiting| !Arc::ptr_eq(waiting, signal));
    }

    /// Waits, as the driver if no other worker drives, until `signal` is notified or there are events.
    fn idle(&self, signal: &Arc<Signal>, wake: &mut Vec<Waker>, hand_over_from: usize) {
        // Listed before the look at the driver, so that whoever drives sees this worker when it leaves.
        lock(&self.standby).push(signal.clone());
        let Some(mut polled) = self.try_polled() else {
            if signal.change(RUNNING, PARKED) {
                while signal.state.load(Ordering::SeqCst) == PARKED {
                    thread::park();
                }
            }
            self.leave_standby(signal);
            return;
        };
        self.leave_standby(signal);
        if signal.change(RUNNING, DRIVING) {
            self.turn(&mut polled, None, wake);
            // Not waiting any more, so that the wake-ups below need no interrupt.
            signal.change(DRIVING, RUNNING);
        }
        drop(polled);
        let woken = wake.len();
        wake.drain(..).for_each(Waker::wake);
        if signal.state.load(Ordering::SeqCst) != NOTIFIED {
            return;
        }
        if woken < hand_over_from {
            self.left_undriven();
            return;
        }
        let next = lock(&self.standby).pop();
        if let Some(next) = next {
            next.wake_by_ref();
        }
    }
}

impl Drop for Reactor {
    fn drop(&mut self) {
        if let Some(watcher) = self.watcher.get() {
            watcher.unpark();
        }
    }
}

/// The worker is polling its future, which has not been woken since the poll began.
const RUNNING: usize = 0;
const NOTIFIED: usize = 1;
const PARKED: usize = 2;
/// The worker waits, or is about to, in the reactor.
const DRIVING: usize = 3;

/// What wakes one worker.
struct Signal {
    state: AtomicUsize,
    thread: Thread,
    reactor: Arc<Reactor>,
}

impl Signal {
    fn change(&self, from: usize, to: usize) -> bool {
        self.state
            .compare_exchange(from, to, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
    }
}

impl Wake for Signal {
    fn wake(self: Arc<Self>) {
        self.wake_by_ref();
    }

    fn wake_by_ref(self: &Arc<Self>) {
        match self.state.swap(NOTIFIED, Ordering::SeqCst) {
            PARKED => self.thread.unpark(),
            DRIVING => {
                // Fails only if the reactor is gone, with its driver.
                let _ = self.reactor.interrupt.wake();
            }
            _ => {}
        }
    }
}

/// Drives `future` to completion on this worker thread, serving `reactor`'s sockets while it has nothing to run.
/// A driver that leaves with work of its own wakes another worker to drive only when its turn woke `hand_over_from`
/// tasks or more. Above one, fewer workers are awake under light load, and the sockets wait while the one that is runs
/// a long task.
pub(crate) fn block_on<F: Future>(
    reactor: &Arc<Reactor>,
    hand_over_from: usize,
    future: F,
) -> F::Output {
    let signal = Arc::new(Signal {
        state: AtomicUsize::new(RUNNING),
        thread: thread::current(),
        reactor: reactor.clone(),
    });
    let waker = Waker::from(signal.clone());
    let mut cx = Context::from_waker(&waker);
    let mut future = pin!(future);
    let mut wake = Vec::new();
    loop {
        signal.state.store(RUNNING, Ordering::SeqCst);
        if let Poll::Ready(value) = future.as_mut().poll(&mut cx) {
            return value;
        }
        if signal.state.load(Ordering::SeqCst) == NOTIFIED {
            // More to run at once: look at the sockets without waiting, so that a busy worker does not starve them.
            if let Some(mut polled) = reactor.try_polled() {
                reactor.turn(&mut polled, Some(Duration::ZERO), &mut wake);
            }
            wake.drain(..).for_each(Waker::wake);
        } else {
            reactor.idle(&signal, &mut wake, hand_over_from);
        }
    }
}

/// Whether moving `done` of `wanted` bytes shows that a socket has nothing more to read, or no more room to write.
/// That holds for stream sockets on epoll and kqueue, for a transfer too small for the system to have cut short
/// itself. Urgent data also cuts a read short; the protocols served here do not send it.
fn exhausted(done: usize, wanted: usize) -> bool {
    cfg!(any(
        target_os = "linux",
        target_os = "android",
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd",
        target_os = "netbsd",
        target_os = "openbsd",
    )) && 0 < done
        && done < wanted
        && done < 1 << 30
}

/// Runs `operation` whenever `direction` may be ready, until it does not report that it would block. Returns also the
/// events seen before it ran.
fn poll_io<T>(
    direction: &Readiness,
    cx: &mut Context<'_>,
    mut operation: impl FnMut() -> io::Result<T>,
) -> Poll<(u64, io::Result<T>)> {
    loop {
        let seen = ready!(direction.poll_ready(cx));
        match operation() {
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => direction.would_block(seen),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            result => return Poll::Ready((seen, result)),
        }
    }
}

/// A socket of one reactor.
pub(crate) struct Registered<S: Source> {
    io: S,
    socket: Arc<Socket>,
    key: usize,
    reactor: Arc<Reactor>,
}

impl<S: Source> Drop for Registered<S> {
    fn drop(&mut self) {
        // Closing the descriptor ends the registration in any case.
        let _ = self.reactor.registry.deregister(&mut self.io);
        // Dropped with the lock released: it may hold the last waker of a task, whose destructor closes a socket.
        let removed = { lock(&self.reactor.sockets).remove(&self.key) };
        drop(removed);
    }
}

impl<S: Source> Registered<S> {
    pub(crate) fn get(&self) -> &S {
        &self.io
    }

    pub(crate) fn reactor(&self) -> &Arc<Reactor> {
        &self.reactor
    }
}

impl Registered<mio::net::TcpListener> {
    pub(crate) fn poll_accept(
        &self,
        cx: &mut Context<'_>,
    ) -> Poll<io::Result<(mio::net::TcpStream, std::net::SocketAddr)>> {
        poll_io(&self.socket.read, cx, || self.io.accept()).map(|(_, result)| result)
    }
}

impl Registered<mio::net::TcpStream> {
    pub(crate) fn poll_read(
        &self,
        cx: &mut Context<'_>,
        buf: &mut [u8],
    ) -> Poll<io::Result<usize>> {
        let (seen, result) = ready!(poll_io(&self.socket.read, cx, || (&self.io).read(buf)));
        if let Ok(read) = result
            && exhausted(read, buf.len())
        {
            self.socket.read.drained(seen);
        }
        Poll::Ready(result)
    }

    pub(crate) fn poll_write(&self, cx: &mut Context<'_>, buf: &[u8]) -> Poll<io::Result<usize>> {
        let (seen, result) = ready!(poll_io(&self.socket.write, cx, || (&self.io).write(buf)));
        if let Ok(written) = result
            && exhausted(written, buf.len())
        {
            self.socket.write.drained(seen);
        }
        Poll::Ready(result)
    }

    /// Ready once a connection being made is up, or has failed.
    pub(crate) fn poll_connected(&self, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        poll_io(&self.socket.write, cx, || {
            if let Some(error) = self.io.take_error()? {
                return Err(error);
            }
            let Err(error) = self.io.peer_addr() else {
                return Ok(());
            };
            // The connection may have failed since the look above, and then has its own reason.
            match self.io.take_error()? {
                Some(cause) => Err(cause),
                None if error.kind() == io::ErrorKind::NotConnected => {
                    Err(io::ErrorKind::WouldBlock.into())
                }
                None => Err(error),
            }
        })
        .map(|(_, result)| result)
    }
}
