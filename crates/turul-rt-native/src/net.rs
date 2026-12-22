//! TCP sockets on `async-io`, as `futures-io` streams.

use std::future::{Future, poll_fn};
use std::io::{self, Read};
use std::net::{Shutdown, SocketAddr, ToSocketAddrs};
use std::pin::{Pin, pin};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::task::{Context, Poll, ready};

use async_io::Async;
use atomic_waker::AtomicWaker;
use turul_rt_core::RuntimeHandle;

/// A listening TCP socket.
///
/// A socket made while a native runtime is current belongs to that runtime: once it has shut down, accepting,
/// reading and writing on the socket fail, those already waiting included. One made outside a runtime belongs to none.
pub struct TcpListener {
    socket: Async<std::net::TcpListener>,
    owner: Owner,
}

/// The sockets of one runtime: whether it has shut down, and what to wake when it does.
#[derive(Default)]
pub(crate) struct Sockets {
    closed: AtomicBool,
    waiting: Mutex<Vec<Weak<AtomicWaker>>>,
}

impl Sockets {
    pub(crate) fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        let waiting =
            std::mem::take(&mut *self.waiting.lock().unwrap_or_else(PoisonError::into_inner));
        for waker in waiting.iter().filter_map(Weak::upgrade) {
            waker.wake();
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
        let owner = Owner::current();
        owner.open()?;
        Async::<std::net::TcpListener>::bind(addr).map(|socket| Self { socket, owner })
    }

    /// Waits for the next connection.
    pub async fn accept(&self) -> io::Result<(TcpStream, SocketAddr)> {
        // A place of its own for each accept, since several may wait on one listener.
        let waiter = self.owner.waiter();
        let mut accepting = pin!(self.socket.accept());
        let (stream, peer) = poll_fn(|cx| {
            self.owner
                .poll(&waiter, cx, |cx| accepting.as_mut().poll(cx))
        })
        .await?;
        // A peer that has already reset the connection makes this fail on some platforms; the connection is then
        // dead, and one such client must not stop the listener.
        let _ = stream.get_ref().set_nodelay(true);
        Ok((TcpStream::new(stream, true, self.owner.clone()), peer))
    }

    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        self.socket.get_ref().local_addr()
    }
}

/// A connected TCP socket.
pub struct TcpStream {
    socket: Async<std::net::TcpStream>,
    /// The connection was accepted. One that is waits mostly for its peer's next request, so a read that empties it
    /// makes the next wait before it asks the operating system. A connection this process opened reads replies and
    /// streams that have often arrived already, which waiting would delay.
    accepted: bool,
    /// The next read waits to hear of more before it asks the operating system.
    drained: bool,
    owner: Owner,
    /// Where a waiting read and a waiting write are woken from at shutdown.
    reading: Arc<AtomicWaker>,
    writing: Arc<AtomicWaker>,
}

impl TcpStream {
    fn new(socket: Async<std::net::TcpStream>, accepted: bool, owner: Owner) -> Self {
        let (reading, writing) = (owner.waiter(), owner.waiter());
        Self {
            socket,
            accepted,
            drained: false,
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
        let mut connecting = pin!(Self::connect_socket(host, port));
        let socket =
            poll_fn(|cx| owner.poll(&waiter, cx, |cx| connecting.as_mut().poll(cx))).await?;
        Ok(Self::new(socket, false, owner))
    }

    async fn connect_socket(host: &str, port: u16) -> io::Result<Async<std::net::TcpStream>> {
        let addresses = match host.parse::<std::net::IpAddr>() {
            Ok(ip) => vec![SocketAddr::new(ip, port)],
            Err(_) => resolve(host.to_owned(), port).await?,
        };
        let mut last = io::Error::new(io::ErrorKind::NotFound, "the host resolved to no address");
        for address in addresses {
            match Async::<std::net::TcpStream>::connect(address).await {
                Ok(stream) => {
                    stream.get_ref().set_nodelay(true)?;
                    return Ok(stream);
                }
                Err(error) => last = error,
            }
        }
        Err(last)
    }

    pub fn peer_addr(&self) -> io::Result<SocketAddr> {
        self.socket.get_ref().peer_addr()
    }
}

/// Name resolution blocks, so it runs on its own thread and the caller waits on a channel.
#[allow(clippy::disallowed_methods)]
async fn resolve(host: String, port: u16) -> io::Result<Vec<SocketAddr>> {
    let (send, receive) = async_channel::bounded(1);
    std::thread::Builder::new()
        .name("turul-rt-native-resolve".into())
        .spawn(move || {
            let _ = send.send_blocking(
                (host.as_str(), port)
                    .to_socket_addrs()
                    .map(Iterator::collect),
            );
        })?;
    receive.recv().await.unwrap_or_else(|_| {
        Err(io::Error::other(
            "the resolver thread ended without an answer",
        ))
    })
}

impl TcpStream {
    fn read_socket(&mut self, cx: &mut Context<'_>, buf: &mut [u8]) -> Poll<io::Result<usize>> {
        loop {
            if self.drained {
                ready!(self.socket.poll_readable(cx))?;
                self.drained = false;
            }
            let mut socket = self.socket.get_ref();
            match socket.read(buf) {
                Ok(read) => {
                    // A read that did not fill the buffer took all there was. Waiting arms the poller, which reports
                    // what has arrived since, so nothing is missed.
                    let emptied = self.accepted && read > 0 && read < buf.len();
                    self.drained = emptied;
                    return Poll::Ready(Ok(read));
                }
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                    if self.accepted {
                        self.drained = true;
                    } else {
                        ready!(self.socket.poll_readable(cx))?;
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
        match Pin::new(&mut self.socket).poll_write(cx, buf) {
            Poll::Pending => self.owner.wait(&self.writing, cx),
            ready => ready,
        }
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        self.owner.open()?;
        match Pin::new(&mut self.socket).poll_flush(cx) {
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
        Poll::Ready(match self.socket.get_ref().shutdown(Shutdown::Write) {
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
