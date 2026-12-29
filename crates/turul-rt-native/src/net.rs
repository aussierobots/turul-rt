//! TCP sockets as `futures-io` streams, on `async-io` or on the runtime's own reactor where it has one.

use std::collections::BTreeMap;
use std::future::{Future, poll_fn};
use std::io::{self, Read};
use std::net::{Shutdown, SocketAddr, ToSocketAddrs};
use std::pin::{Pin, pin};
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex, PoisonError, Weak};
use std::task::{Context, Poll, Wake, Waker, ready};
use turul_rt_core::net::DEFAULT_BACKLOG;

use crate::driving::Source as _;

use async_io::Async;
use atomic_waker::AtomicWaker;
use turul_rt_core::RuntimeHandle;

use crate::Driver;
use crate::driving::JoinHandle;
use crate::driving::Tuning;
use crate::reactor::{Driven, Reactor, Registered};

/// Sets how many connections a listening socket queues before they are accepted.
fn queue(listener: &std::net::TcpListener, backlog: u32) -> io::Result<()> {
    socket2::SockRef::from(listener).listen(i32::try_from(backlog).unwrap_or(i32::MAX))
}

/// What a listener waits on.
enum Listening {
    Async(Async<std::net::TcpListener>),
    Own(Registered<mio::net::TcpListener>),
}

impl Listening {
    fn bind(addr: SocketAddr, backlog: u32, reactor: Option<Arc<Driven>>) -> io::Result<Self> {
        if let Some(reactor) = reactor {
            // Bound as `async-io` binds it, so that both have the same socket options.
            let listener = std::net::TcpListener::bind(addr)?;
            queue(&listener, backlog)?;
            listener.set_nonblocking(true)?;
            let listener = mio::net::TcpListener::from_std(listener);
            return reactor
                .register(listener, mio::Interest::READABLE)
                .map(Self::Own);
        }
        let listener = Async::<std::net::TcpListener>::bind(addr)?;
        queue(listener.get_ref(), backlog)?;
        Ok(Self::Async(listener))
    }
}

/// What a connection waits on.
enum Connected {
    Async(Async<std::net::TcpStream>),
    Own(Registered<mio::net::TcpStream>),
}

impl Connected {
    async fn connect(address: SocketAddr, reactor: Option<&Arc<Driven>>) -> io::Result<Self> {
        if let Some(reactor) = reactor {
            let socket = mio::net::TcpStream::connect(address)?;
            let socket = reactor.register(socket, BOTH)?;
            poll_fn(|cx| socket.poll_connected(cx)).await?;
            return Ok(Self::Own(socket));
        }
        Async::<std::net::TcpStream>::connect(address)
            .await
            .map(Self::Async)
    }

    fn set_nodelay(&self) -> io::Result<()> {
        match self {
            Self::Async(socket) => socket.get_ref().set_nodelay(true),
            Self::Own(socket) => socket.get().set_nodelay(true),
        }
    }

    fn peer_addr(&self) -> io::Result<SocketAddr> {
        match self {
            Self::Async(socket) => socket.get_ref().peer_addr(),
            Self::Own(socket) => socket.get().peer_addr(),
        }
    }

    fn shutdown_write(&self) -> io::Result<()> {
        match self {
            Self::Async(socket) => socket.get_ref().shutdown(Shutdown::Write),
            Self::Own(socket) => socket.get().shutdown(Shutdown::Write),
        }
    }
}

const BOTH: mio::Interest = mio::Interest::READABLE.add(mio::Interest::WRITABLE);

/// A listening TCP socket.
///
/// A socket made while a native runtime is current belongs to that runtime: once it has shut down, accepting,
/// reading and writing on the socket fail, those already waiting included. One made outside a runtime belongs to none.
pub struct TcpListener {
    socket: Listening,
    owner: Owner,
}

/// The sockets of one runtime: whether it has shut down, and what to wake when it does.
#[derive(Default)]
pub(crate) struct Sockets {
    closed: AtomicBool,
    waiting: Mutex<Vec<Weak<AtomicWaker>>>,
    /// The runtime's own reactors: none, one that its workers drive in turn, or one for each worker.
    reactors: Vec<Arc<Driven>>,
    /// The threads that watch them.
    watchers: Mutex<Vec<JoinHandle<()>>>,
    /// The sockets given a reactor so far.
    placed: AtomicUsize,
    /// The places for its name lookups.
    pub(crate) lookups: Lookups,
    /// The runtime's timers registered so far, each on its first wait.
    #[cfg(feature = "counters")]
    pub(crate) timers: std::sync::atomic::AtomicU64,
}

impl Sockets {
    /// The sockets of a runtime with `workers` threads. Its workers serve reactors of its own, so without any there are
    /// none.
    pub(crate) fn new(
        driver: Driver,
        workers: usize,
        tuning: Tuning,
        lookups: Lookups,
    ) -> io::Result<Self> {
        let tuning = Tuning {
            share_woken: driver == Driver::MioFewShare,
            ..tuning
        };
        let sockets = Self {
            lookups,
            reactors: (0..match driver {
                Driver::Mio | Driver::MioFew | Driver::MioFewShare => workers.min(1),
                Driver::MioPerWorker => workers,
                _ => 0,
            })
                .map(|_| Reactor::driven(driver.watched(), tuning))
                .collect::<io::Result<_>>()?,
            ..Self::default()
        };
        if driver.watched() {
            let watchers = sockets.reactors.iter().map(Driven::watch);
            *sockets
                .watchers
                .lock()
                .unwrap_or_else(PoisonError::into_inner) = watchers.collect::<io::Result<_>>()?;
        }
        Ok(sockets)
    }

    /// What the drivers of its reactors and their watchers did, and the timers registered.
    #[cfg(feature = "counters")]
    pub(crate) fn counts(&self) -> Vec<(&'static str, u64)> {
        let mut totals: Vec<(&'static str, u64)> = Vec::new();
        for (name, count) in self.reactors.iter().flat_map(|reactor| reactor.counts()) {
            match totals.iter_mut().find(|(known, _)| *known == name) {
                Some((_, total)) => *total += count,
                None => totals.push((name, count)),
            }
        }
        let timers = self.timers.load(Ordering::Relaxed);
        totals.push(("timers_registered", timers));
        totals
    }

    /// The reactor that worker `index` serves.
    pub(crate) fn reactor_of(&self, index: usize) -> Option<Arc<Driven>> {
        let count = self.reactors.len();
        (count > 0).then(|| self.reactors[index % count].clone())
    }

    /// The reactor for the next socket and the worker that serves it where each has its own: each in turn that has not
    /// failed, or a failed one when all have, which then refuses the socket.
    fn place(&self) -> Option<(usize, Arc<Driven>)> {
        let next = || {
            let at = self.placed.fetch_add(1, Ordering::Relaxed);
            let index = at.checked_rem(self.reactors.len())?;
            Some((index, self.reactors[index].clone()))
        };
        (1..self.reactors.len())
            .map(|_| next())
            .find(|placed| {
                placed
                    .as_ref()
                    .is_some_and(|(_, reactor)| !reactor.source().failed())
            })
            .unwrap_or_else(next)
    }

    /// Whether the runtime has more than one reactor, so that which has a socket says where its task is best run.
    fn has_several_reactors(&self) -> bool {
        self.reactors.len() > 1
    }

    pub(crate) fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        let waiting =
            std::mem::take(&mut *self.waiting.lock().unwrap_or_else(PoisonError::into_inner));
        for waker in waiting.iter().filter_map(Weak::upgrade) {
            waker.wake();
        }
        {
            self.reactors.iter().for_each(|reactor| reactor.stop());
            let watchers =
                std::mem::take(&mut *self.watchers.lock().unwrap_or_else(PoisonError::into_inner));
            for watcher in watchers {
                // One that panicked has already reported it.
                let _ = watcher.join();
            }
        }
    }
}

/// The runtime a socket belongs to, if it belongs to one.
#[derive(Clone)]
struct Owner(Option<Arc<Sockets>>);

impl Owner {
    /// The runtime current on the calling thread, if it is a native one.
    fn current() -> Self {
        Self(RuntimeHandle::try_current().and_then(|handle| crate::sockets_of(&handle)))
    }

    fn reactor(&self) -> Option<Arc<Driven>> {
        self.place().map(|(_, reactor)| reactor)
    }

    fn lookups(&self) -> Lookups {
        self.0
            .as_ref()
            .map_or_else(|| UNOWNED.clone(), |sockets| sockets.lookups.clone())
    }

    /// As [`Owner::reactor`], with the worker that serves it.
    fn place(&self) -> Option<(usize, Arc<Driven>)> {
        self.0.as_ref().and_then(|sockets| sockets.place())
    }

    /// Asks that the tasks spawned next on this thread belong to `worker`, where the runtime's workers each have a
    /// reactor. Only a scheduler whose tasks have owners heeds it.
    fn keep_with(&self, worker: Option<usize>) {
        if self
            .0
            .as_ref()
            .is_some_and(|sockets| sockets.has_several_reactors())
        {
            turul_rt_executor::place_next(worker);
        }
    }

    /// A place for one waiting operation to be woken from when the runtime shuts down.
    fn waiter(&self) -> Arc<AtomicWaker> {
        let waker = Arc::<AtomicWaker>::default();
        if let Some(sockets) = &self.0 {
            let mut waiting = sockets
                .waiting
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            // Places whose operation has gone are cleared before the list grows.
            if waiting.len() == waiting.capacity() {
                waiting.retain(|waker| waker.strong_count() > 0);
                // Room for as many again, so that a list nearly full of live places is not swept at every push.
                let live = waiting.len();
                waiting.reserve(live.max(4));
            }
            waiting.push(Arc::downgrade(&waker));
        }
        waker
    }

    fn open(&self) -> io::Result<()> {
        match &self.0 {
            Some(sockets) if sockets.closed.load(Ordering::SeqCst) => Err(io::Error::new(
                io::ErrorKind::NotConnected,
                "the runtime this socket belongs to has shut down",
            )),
            _ => Ok(()),
        }
    }

    /// What an operation that found nothing to do returns: it waits, and `waiter` wakes it if the runtime shuts down
    /// meanwhile.
    fn wait<T>(&self, waiter: &AtomicWaker, cx: &mut Context<'_>) -> Poll<io::Result<T>> {
        // Registered before the look, so that a shutdown in between wakes it.
        waiter.register(cx.waker());
        match self.open() {
            Ok(()) => Poll::Pending,
            Err(error) => Poll::Ready(Err(error)),
        }
    }

    /// Polls an operation of its own, such as an accept, with `waiter` for its shutdown.
    fn poll<T>(
        &self,
        waiter: &AtomicWaker,
        cx: &mut Context<'_>,
        operation: impl FnOnce(&mut Context<'_>) -> Poll<io::Result<T>>,
    ) -> Poll<io::Result<T>> {
        self.open()?;
        match operation(cx) {
            Poll::Pending => self.wait(waiter, cx),
            ready => ready,
        }
    }
}

impl TcpListener {
    /// Binds to `addr`. Port 0 picks a free port, which [`TcpListener::local_addr`] reports.
    pub async fn bind(addr: SocketAddr) -> io::Result<Self> {
        Self::bind_with_backlog(addr, DEFAULT_BACKLOG).await
    }

    /// [`TcpListener::bind`], queueing at most `backlog` connections that have not been accepted.
    pub async fn bind_with_backlog(addr: SocketAddr, backlog: u32) -> io::Result<Self> {
        let owner = Owner::current();
        owner.open()?;
        Listening::bind(addr, backlog, owner.reactor()).map(|socket| Self { socket, owner })
    }

    /// Waits for the next connection.
    ///
    /// Where each worker has a reactor and tasks belong to workers, what is spawned next by the accepting task, before
    /// it next waits, belongs to the worker whose reactor has the connection.
    pub async fn accept(&self) -> io::Result<(TcpStream, SocketAddr)> {
        self.owner.keep_with(None);
        // A place of its own for each accept, since several may wait on one listener.
        let waiter = self.owner.waiter();
        let (stream, peer) = match &self.socket {
            Listening::Async(socket) => {
                let mut accepting = pin!(socket.accept());
                let (stream, peer) = poll_fn(|cx| {
                    self.owner
                        .poll(&waiter, cx, |cx| accepting.as_mut().poll(cx))
                })
                .await?;
                (Connected::Async(stream), peer)
            }
            Listening::Own(listener) => {
                let accepting = listener.accepting();
                let (stream, peer) =
                    poll_fn(|cx| self.owner.poll(&waiter, cx, |cx| accepting.poll(cx))).await?;
                let home = self.owner.place();
                let stream = home
                    .as_ref()
                    .map_or_else(|| listener.driven(), |(_, reactor)| reactor)
                    .register(stream, BOTH)?;
                self.owner.keep_with(home.map(|(worker, _)| worker));
                (Connected::Own(stream), peer)
            }
        };
        // A peer that has already reset the connection makes this fail on some platforms; the connection is then
        // dead, and one such client must not stop the listener.
        let _ = stream.set_nodelay();
        Ok((TcpStream::new(stream, true, self.owner.clone()), peer))
    }

    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        match &self.socket {
            Listening::Async(socket) => socket.get_ref().local_addr(),
            Listening::Own(socket) => socket.get().local_addr(),
        }
    }
}

/// A connected TCP socket.
pub struct TcpStream {
    socket: Connected,
    /// Present on an accepted connection. One waits mostly for its peer's next request, so a read that empties it
    /// makes the next wait before it asks the operating system. A connection this process opened reads replies and
    /// streams that have often arrived already, which waiting would delay.
    report: Option<Arc<Report>>,
    /// Where an accepted connection's next read stands.
    next: Next,
    owner: Owner,
    /// Where a waiting read and a waiting write are woken from at shutdown.
    reading: Arc<AtomicWaker>,
    writing: Arc<AtomicWaker>,
}

/// What an accepted connection does for its next read.
enum Next {
    /// Asks the operating system.
    Ask,
    /// The last read emptied the socket: asks the reactor to report what arrives.
    Listen,
    /// Waits for that report.
    Wait,
}

/// The reactor's report that a socket has something to read. It is taken from the waker being woken, not from asking
/// `async-io`: that judges a report old when the wait in progress at registration made it, and a task that runs late
/// registers during the next wait every time, so it would never read.
struct Report {
    made: AtomicBool,
    reader: Arc<AtomicWaker>,
}

impl Wake for Report {
    fn wake(self: Arc<Self>) {
        self.wake_by_ref();
    }

    fn wake_by_ref(self: &Arc<Self>) {
        self.made.store(true, Ordering::Release);
        self.reader.wake();
    }
}

#[cfg(unix)]
impl std::os::fd::AsFd for TcpStream {
    fn as_fd(&self) -> std::os::fd::BorrowedFd<'_> {
        match &self.socket {
            Connected::Async(socket) => socket.get_ref().as_fd(),
            Connected::Own(socket) => socket.get().as_fd(),
        }
    }
}

#[cfg(windows)]
impl std::os::windows::io::AsSocket for TcpStream {
    fn as_socket(&self) -> std::os::windows::io::BorrowedSocket<'_> {
        match &self.socket {
            Connected::Async(socket) => socket.get_ref().as_socket(),
            Connected::Own(socket) => socket.get().as_socket(),
        }
    }
}

impl TcpStream {
    /// The runtime's own reactor that reports this socket, if one does.
    #[cfg(test)]
    pub(crate) fn reactor(&self) -> Option<&Arc<Driven>> {
        match &self.socket {
            Connected::Own(socket) => Some(socket.driven()),
            Connected::Async(_) => None,
        }
    }

    fn new(socket: Connected, accepted: bool, owner: Owner) -> Self {
        let (reading, writing) = (owner.waiter(), owner.waiter());
        let report = accepted.then(|| {
            Arc::new(Report {
                made: AtomicBool::new(false),
                reader: Arc::clone(&reading),
            })
        });
        Self {
            socket,
            report,
            next: Next::Ask,
            owner,
            reading,
            writing,
        }
    }

    /// Resolves `host` and connects to the first address that accepts. An IP literal is not resolved.
    pub async fn connect(host: &str, port: u16) -> io::Result<Self> {
        let owner = Owner::current();
        owner.open()?;
        let waiter = owner.waiter();
        let reactor = owner.reactor();
        let lookups = owner.lookups();
        let mut connecting = pin!(Self::connect_socket(host, port, reactor.as_ref(), &lookups));
        let socket =
            poll_fn(|cx| owner.poll(&waiter, cx, |cx| connecting.as_mut().poll(cx))).await?;
        Ok(Self::new(socket, false, owner))
    }

    async fn connect_socket(
        host: &str,
        port: u16,
        reactor: Option<&Arc<Driven>>,
        lookups: &Lookups,
    ) -> io::Result<Connected> {
        let addresses = match host.parse::<std::net::IpAddr>() {
            Ok(ip) => vec![SocketAddr::new(ip, port)],
            Err(_) => {
                let host = host.to_owned();
                resolve(lookups, move || {
                    (host.as_str(), port)
                        .to_socket_addrs()
                        .map(Iterator::collect)
                })
                .await?
            }
        };
        let mut last = io::Error::new(io::ErrorKind::NotFound, "the host resolved to no address");
        for address in addresses {
            match Connected::connect(address, reactor).await {
                Ok(stream) => {
                    stream.set_nodelay()?;
                    return Ok(stream);
                }
                Err(error) => last = error,
            }
        }
        Err(last)
    }

    pub fn peer_addr(&self) -> io::Result<SocketAddr> {
        self.socket.peer_addr()
    }
}

/// The most name lookups a runtime has under way at once, each on a thread of its own, unless its options say
/// otherwise.
pub(crate) const DNS_LOOKUPS: usize = 64;

/// The places for the name lookups under way, given out in the order they were asked for.
///
/// A waiter is woken with no lock held. A wake may drop the task it wakes there and then, and that task's wait takes
/// this lock to leave the queue.
#[derive(Clone)]
pub(crate) struct Lookups(Arc<Mutex<Places>>);

struct Places {
    most: usize,
    taken: usize,
    /// Those waiting, by the order in which they asked.
    waiting: BTreeMap<u64, Waker>,
    /// How many may wait, where that is limited.
    most_waiting: Option<usize>,
    asked: u64,
}

/// One lookup's place, freed when it is dropped.
pub(crate) struct Place(Lookups);

/// A wait for a place.
struct Asking<'a> {
    lookups: &'a Lookups,
    /// Its turn, while it is or was in the queue and has not taken the place given to it.
    turn: Option<u64>,
}

impl Lookups {
    /// `most` places, and at most `most_waiting` waiting for one, where that is given.
    pub(crate) fn new(most: usize, most_waiting: Option<usize>) -> Self {
        Self(Arc::new(Mutex::new(Places {
            most,
            taken: 0,
            waiting: BTreeMap::new(),
            most_waiting,
            asked: 0,
        })))
    }

    #[cfg(test)]
    pub(crate) fn most(&self) -> usize {
        self.places().most
    }

    #[cfg(test)]
    pub(crate) fn most_waiting(&self) -> Option<usize> {
        self.places().most_waiting
    }

    /// Waits for a place, or fails at once if as many as may wait already do. Dropping the future leaves the queue.
    pub(crate) fn place(&self) -> impl Future<Output = io::Result<Place>> + Send + '_ {
        Asking {
            lookups: self,
            turn: None,
        }
    }

    fn places(&self) -> std::sync::MutexGuard<'_, Places> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Passes a freed place to the first in the queue, or counts it free.
    fn free(&self) {
        let next = {
            let mut places = self.places();
            let next = places.waiting.pop_first();
            if next.is_none() {
                places.taken -= 1;
            }
            next
        };
        if let Some((_, waker)) = next {
            waker.wake();
        }
    }
}

impl Future for Asking<'_> {
    type Output = io::Result<Place>;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<Place>> {
        let lookups = self.lookups;
        let mut places = lookups.places();
        // Dropped after the lock is let go: a waker's destructor may come back here.
        let mut replaced = None;
        match self.turn {
            None if places.taken < places.most => places.taken += 1,
            None if places
                .most_waiting
                .is_some_and(|most| places.waiting.len() >= most) =>
            {
                return Poll::Ready(Err(io::Error::new(
                    io::ErrorKind::ResourceBusy,
                    "as many name lookups are waiting for a place as may",
                )));
            }
            None => {
                let turn = places.asked;
                places.asked += 1;
                places.waiting.insert(turn, cx.waker().clone());
                self.turn = Some(turn);
                return Poll::Pending;
            }
            // Out of the queue means that a place was passed to it.
            Some(turn) => {
                if let Some(waker) = places.waiting.get_mut(&turn) {
                    replaced = Some(std::mem::replace(waker, cx.waker().clone()));
                    drop(places);
                    drop(replaced);
                    return Poll::Pending;
                }
                self.turn = None;
            }
        }
        drop(places);
        drop(replaced);
        Poll::Ready(Ok(Place(lookups.clone())))
    }
}

impl Drop for Asking<'_> {
    fn drop(&mut self) {
        let Some(turn) = self.turn else {
            return;
        };
        let left = {
            let mut places = self.lookups.places();
            places.waiting.remove(&turn)
        };
        // Not in the queue, so a place was passed to it that it will not take.
        if left.is_none() {
            self.lookups.free();
        }
    }
}

impl Default for Lookups {
    fn default() -> Self {
        Self::new(DNS_LOOKUPS, None)
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        self.0.free();
    }
}

/// The places of lookups made outside a runtime of this backend.
static UNOWNED: LazyLock<Lookups> = LazyLock::new(Lookups::default);

/// Name resolution blocks, so it runs on its own thread and the caller waits on a channel. The lookup holds its place
/// until the resolver returns, whether or not its caller still waits.
#[allow(clippy::disallowed_methods)]
pub(crate) async fn resolve(
    lookups: &Lookups,
    lookup: impl FnOnce() -> io::Result<Vec<SocketAddr>> + Send + 'static,
) -> io::Result<Vec<SocketAddr>> {
    let place = lookups.place().await?;
    let (send, receive) = async_channel::bounded(1);
    std::thread::Builder::new()
        .name("turul-rt-native-resolve".into())
        .spawn(move || {
            let answer = lookup();
            drop(place);
            let _ = send.send_blocking(answer);
        })?;
    receive.recv().await.unwrap_or_else(|_| {
        Err(io::Error::other(
            "the resolver thread ended without an answer",
        ))
    })
}

impl TcpStream {
    fn read_socket(&mut self, cx: &mut Context<'_>, buf: &mut [u8]) -> Poll<io::Result<usize>> {
        let waiting = match &self.socket {
            // Its reactor keeps track of what is left to read.
            Connected::Own(socket) => return socket.poll_read(cx, buf),
            Connected::Async(socket) => socket,
        };
        loop {
            if let Some(report) = &self.report {
                if let Next::Listen = self.next {
                    report.made.store(false, Ordering::Relaxed);
                    let waker = Waker::from(Arc::clone(report));
                    let mut listening = Context::from_waker(&waker);
                    // A first `Ready` can be for a report already acted on: asking again then arms the reactor, which
                    // reports data that is there already.
                    self.next = if waiting.poll_readable(&mut listening)?.is_ready()
                        && waiting.poll_readable(&mut listening)?.is_ready()
                    {
                        Next::Ask
                    } else {
                        Next::Wait
                    };
                }
                if let Next::Wait = self.next {
                    // Registered before the look, so that a report made in between wakes it.
                    self.reading.register(cx.waker());
                    if !report.made.load(Ordering::Acquire) {
                        return Poll::Pending;
                    }
                    self.next = Next::Ask;
                }
            }
            let mut socket = waiting.get_ref();
            match socket.read(buf) {
                Ok(read) => {
                    // A read that did not fill the buffer took all there was. Listening arms the poller, which reports
                    // what has arrived since, so nothing is missed.
                    if self.report.is_some() && read > 0 && read < buf.len() {
                        self.next = Next::Listen;
                    }
                    return Poll::Ready(Ok(read));
                }
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                    if self.report.is_some() {
                        self.next = Next::Listen;
                    } else {
                        ready!(waiting.poll_readable(cx))?;
                    }
                }
                Err(error) => return Poll::Ready(Err(error)),
            }
        }
    }
}

impl futures_io::AsyncRead for TcpStream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut [u8],
    ) -> Poll<io::Result<usize>> {
        self.owner.open()?;
        match self.read_socket(cx, buf) {
            Poll::Pending => self.owner.wait(&self.reading, cx),
            ready => ready,
        }
    }
}

impl futures_io::AsyncWrite for TcpStream {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        self.owner.open()?;
        let written = match &mut self.socket {
            Connected::Async(socket) => Pin::new(socket).poll_write(cx, buf),
            Connected::Own(socket) => socket.poll_write(cx, buf),
        };
        match written {
            Poll::Pending => self.owner.wait(&self.writing, cx),
            ready => ready,
        }
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        self.owner.open()?;
        let flushed = match &mut self.socket {
            Connected::Async(socket) => Pin::new(socket).poll_flush(cx),
            // Nothing is held back above the socket.
            Connected::Own(_) => Poll::Ready(Ok(())),
        };
        match flushed {
            Poll::Pending => self.owner.wait(&self.writing, cx),
            ready => ready,
        }
    }

    /// Flushes, then shuts down the sending half, so that the peer reads to the end. The receiving half stays open.
    fn poll_close(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match self.as_mut().poll_flush(cx) {
            Poll::Ready(Ok(())) => {}
            other => return other,
        }
        // `async-io` only flushes on close, so the half is shut down here.
        Poll::Ready(match self.socket.shutdown_write() {
            // The connection is already down, so there is nothing left to close.
            Err(error) if error.kind() == io::ErrorKind::NotConnected => Ok(()),
            result => result,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicUsize;
    use std::task::{Wake, Waker};

    use super::*;

    #[derive(Default)]
    struct Woken(AtomicUsize);

    impl Wake for Woken {
        fn wake(self: Arc<Self>) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }

    fn owner() -> (Arc<Sockets>, Owner) {
        let sockets = Arc::<Sockets>::default();
        (sockets.clone(), Owner(Some(sockets)))
    }

    /// The runtime shuts down between the look that found it running and the registration of the waiter, so no wake-up
    /// will come: the second look has to see it.
    #[test]
    fn an_operation_that_begins_to_wait_as_the_runtime_shuts_down_fails() {
        let (sockets, owner) = owner();
        let waiter = owner.waiter();
        let mut cx = Context::from_waker(Waker::noop());
        let polled = owner.poll(&waiter, &mut cx, |_| {
            sockets.close();
            Poll::<io::Result<()>>::Pending
        });
        assert!(matches!(polled, Poll::Ready(Err(_))));
    }

    /// What `connect` and `accept` wait with is woken by the shutdown, and then fails.
    #[test]
    fn a_waiting_operation_is_woken_by_the_shutdown() {
        let (sockets, owner) = owner();
        let waiter = owner.waiter();
        let woken = Arc::new(Woken::default());
        let waker = Waker::from(woken.clone());
        let mut cx = Context::from_waker(&waker);
        let pending = |_: &mut Context<'_>| Poll::<io::Result<()>>::Pending;
        assert!(owner.poll(&waiter, &mut cx, pending).is_pending());
        sockets.close();
        assert_eq!(woken.0.load(Ordering::SeqCst), 1);
        assert!(matches!(
            owner.poll(&waiter, &mut cx, pending),
            Poll::Ready(Err(_))
        ));
    }

    /// Places left by finished operations are cleared, and the list stays near the number that wait.
    #[test]
    fn the_places_of_finished_operations_are_cleared() {
        let (sockets, owner) = owner();
        let live: Vec<_> = (0..100).map(|_| owner.waiter()).collect();
        for _ in 0..10_000 {
            drop(owner.waiter());
        }
        assert!(sockets.waiting.lock().unwrap().len() < 1_000);
        drop(live);
    }
}
