//! Sockets on `mio`, edge-triggered, served by the runtime's workers in turn (see `driving`). Timers stay with
//! `async-io`, whose own thread serves them while no worker waits in its reactor.

use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll, Waker, ready};
use std::time::Duration;

use mio::event::Source;
use mio::{Events, Interest, Registry, Token};

use crate::driving::{self, Driving};
use crate::readiness::Readiness;

/// The token of the waker that interrupts a driver's wait; sockets count from one.
const INTERRUPT: Token = Token(0);
const EVENTS_PER_TURN: usize = 1024;
/// The key under which a stream's one reader, or writer, waits.
const ONLY: usize = 0;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

struct Socket {
    read: Readiness,
    write: Readiness,
}

/// What only the driving worker touches.
pub(crate) struct Polled {
    poll: mio::Poll,
    events: Events,
}

/// The sockets of one `mio` poller and their readiness.
pub(crate) struct Reactor {
    registry: Registry,
    interrupt: mio::Waker,
    sockets: Mutex<HashMap<usize, Arc<Socket>>>,
    /// Keys for sockets and for accepts, never reused, so that an event fetched for a socket since dropped finds no
    /// other.
    next: AtomicUsize,
}

/// A reactor and the workers' turns at driving it.
pub(crate) type Driven = Driving<Reactor>;

impl Reactor {
    pub(crate) fn driven(watched: bool) -> io::Result<Arc<Driven>> {
        let poll = mio::Poll::new()?;
        let registry = poll.registry().try_clone()?;
        let interrupt = mio::Waker::new(&registry, INTERRUPT)?;
        let reactor = Self {
            registry,
            interrupt,
            sockets: Mutex::default(),
            next: AtomicUsize::new(ONLY + 1),
        };
        let polled = Polled {
            poll,
            events: Events::with_capacity(EVENTS_PER_TURN),
        };
        Ok(Driving::new(reactor, polled, watched))
    }

    fn key(&self) -> usize {
        self.next.fetch_add(1, Ordering::Relaxed)
    }
}

/// Whether a wait for events ran to its end. An interrupted one is taken up again by the next turn. After any other
/// failure the sockets cannot be served, and carrying on would only spin, so the worker that sees it panics.
fn waited(result: io::Result<()>) -> bool {
    match result {
        Ok(()) => true,
        Err(error) if error.kind() == io::ErrorKind::Interrupted => false,
        Err(error) => panic!("the socket reactor could not wait for events: {error}"),
    }
}

impl driving::Source for Reactor {
    type Polled = Polled;

    fn turn(&self, polled: &mut Polled, timeout: Option<Duration>, wake: &mut Vec<Waker>) {
        if !waited(polled.poll.poll(&mut polled.events, timeout)) {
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

    fn interrupt(&self) {
        // A wake-up that does not reach the driver is lost.
        self.interrupt
            .wake()
            .expect("the socket reactor could not be interrupted");
    }
}

impl Driving<Reactor> {
    pub(crate) fn register<S: Source>(
        self: &Arc<Self>,
        mut io: S,
        interest: Interest,
    ) -> io::Result<Registered<S>> {
        let reactor = self.source();
        let key = reactor.key();
        let socket = Arc::new(Socket {
            read: Readiness::new(),
            write: Readiness::new(),
        });
        // Listed before it is registered, so that its first event finds it.
        lock(&reactor.sockets).insert(key, socket.clone());
        let registered = reactor.registry.register(&mut io, Token(key), interest);
        let registered_io = Registered {
            io,
            socket,
            key,
            driven: self.clone(),
        };
        registered.map(|()| registered_io)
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

/// Runs `operation` whenever `direction` may be ready, until it does not report that it would block, waiting as
/// `waiter` meanwhile. Returns also the events seen before it ran.
fn poll_io<T>(
    direction: &Readiness,
    waiter: usize,
    cx: &mut Context<'_>,
    mut operation: impl FnMut() -> io::Result<T>,
) -> Poll<(u64, io::Result<T>)> {
    loop {
        let seen = ready!(direction.poll_ready(waiter, cx));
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
    driven: Arc<Driven>,
}

impl<S: Source> Drop for Registered<S> {
    fn drop(&mut self) {
        let reactor = self.driven.source();
        // Closing the descriptor ends the registration in any case.
        let _ = reactor.registry.deregister(&mut self.io);
        // Dropped with the lock released: it may hold the last waker of a task, whose destructor closes a socket.
        let removed = { lock(&reactor.sockets).remove(&self.key) };
        drop(removed);
    }
}

impl<S: Source> Registered<S> {
    pub(crate) fn get(&self) -> &S {
        &self.io
    }

    pub(crate) fn driven(&self) -> &Arc<Driven> {
        &self.driven
    }
}

impl Registered<mio::net::TcpListener> {
    /// A wait to accept a connection.
    pub(crate) fn accepting(&self) -> Accepting<'_> {
        Accepting {
            listener: self,
            waiter: self.driven.source().key(),
        }
    }
}

/// One wait to accept. Its waker goes when it does.
pub(crate) struct Accepting<'a> {
    listener: &'a Registered<mio::net::TcpListener>,
    waiter: usize,
}

impl Accepting<'_> {
    pub(crate) fn poll(
        &self,
        cx: &mut Context<'_>,
    ) -> Poll<io::Result<(mio::net::TcpStream, std::net::SocketAddr)>> {
        let listener = self.listener;
        poll_io(&listener.socket.read, self.waiter, cx, || {
            listener.io.accept()
        })
        .map(|(_, result)| result)
    }
}

impl Drop for Accepting<'_> {
    fn drop(&mut self) {
        self.listener.socket.read.forget(self.waiter);
    }
}

impl Registered<mio::net::TcpStream> {
    pub(crate) fn poll_read(
        &self,
        cx: &mut Context<'_>,
        buf: &mut [u8],
    ) -> Poll<io::Result<usize>> {
        let (seen, result) = ready!(poll_io(&self.socket.read, ONLY, cx, || (&self.io).read(buf)));
        if let Ok(read) = result
            && exhausted(read, buf.len())
        {
            self.socket.read.drained(seen);
        }
        Poll::Ready(result)
    }

    pub(crate) fn poll_write(&self, cx: &mut Context<'_>, buf: &[u8]) -> Poll<io::Result<usize>> {
        let (seen, result) =
            ready!(poll_io(&self.socket.write, ONLY, cx, || (&self.io).write(buf)));
        if let Ok(written) = result
            && exhausted(written, buf.len())
        {
            self.socket.write.drained(seen);
        }
        Poll::Ready(result)
    }

    /// Ready once a connection being made is up, or has failed.
    pub(crate) fn poll_connected(&self, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        poll_io(&self.socket.write, ONLY, cx, || {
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

#[cfg(all(test, not(readiness_model)))]
mod tests {
    use std::future::poll_fn;
    use std::sync::atomic::AtomicBool;
    use std::sync::mpsc;
    use std::task::Wake;
    use std::thread;

    use super::*;
    use crate::driving::block_on;

    #[derive(Default)]
    struct Flag(AtomicBool);

    impl Wake for Flag {
        fn wake(self: Arc<Self>) {
            self.0.store(true, Ordering::SeqCst);
        }
    }

    #[test]
    fn an_interrupted_wait_is_not_a_failure() {
        assert!(!waited(Err(io::ErrorKind::Interrupted.into())));
    }

    #[test]
    #[should_panic(expected = "could not wait for events")]
    fn any_other_failure_of_a_wait_is_not_passed_over() {
        waited(Err(io::Error::other("broken")));
    }

    /// A driver woken for work of its own, not by a socket, leaves another worker to serve the sockets while it runs it.
    #[test]
    #[allow(clippy::disallowed_methods)]
    fn a_driver_that_leaves_for_its_own_work_hands_over() {
        let reactor = Reactor::driven(false).unwrap();
        let (wakers, waker_of) = mpsc::channel::<Waker>();
        let (finish, finished) = mpsc::channel::<()>();
        // The driver waits once, then computes until it is told to finish.
        let driver = {
            let (reactor, wakers) = (reactor.clone(), wakers.clone());
            thread::spawn(move || {
                let mut polls = 0;
                block_on(
                    &reactor,
                    poll_fn(move |cx| {
                        polls += 1;
                        if polls == 1 {
                            wakers.send(cx.waker().clone()).unwrap();
                            return Poll::Pending;
                        }
                        finished.recv().unwrap();
                        Poll::Ready(())
                    }),
                );
            })
        };
        let wake_driver = waker_of.recv().unwrap();
        while reactor.turns_taken() == 0 {
            thread::yield_now();
        }
        let stop = Arc::new(AtomicBool::new(false));
        let standby = {
            let (reactor, stop) = (reactor.clone(), stop.clone());
            thread::spawn(move || {
                let mut told = false;
                block_on(
                    &reactor,
                    poll_fn(move |cx| {
                        if !told {
                            told = true;
                            wakers.send(cx.waker().clone()).unwrap();
                        }
                        if stop.load(Ordering::SeqCst) {
                            Poll::Ready(())
                        } else {
                            Poll::Pending
                        }
                    }),
                );
            })
        };
        let wake_standby = waker_of.recv().unwrap();
        while reactor.standing_by() == 0 {
            thread::yield_now();
        }

        wake_driver.wake();
        let listener = mio::net::TcpListener::bind("127.0.0.1:0".parse().unwrap()).unwrap();
        let listener = reactor.register(listener, Interest::READABLE).unwrap();
        let seen = Arc::new(Flag::default());
        let waker = Waker::from(seen.clone());
        let accepting = listener.accepting();
        assert!(
            accepting
                .poll(&mut Context::from_waker(&waker))
                .is_pending()
        );
        let _peer = std::net::TcpStream::connect(listener.get().local_addr().unwrap()).unwrap();
        for _ in 0..200 {
            if seen.0.load(Ordering::SeqCst) {
                break;
            }
            thread::sleep(Duration::from_millis(5));
        }
        let served = seen.0.load(Ordering::SeqCst);

        finish.send(()).unwrap();
        stop.store(true, Ordering::SeqCst);
        wake_standby.wake();
        driver.join().unwrap();
        standby.join().unwrap();
        assert!(served, "nobody looked at the sockets");
    }
}
