//! TCP sockets on a runtime's backend, without naming it. A socket belongs to the runtime that made it, whoever polls
//! it. [`Listener`] and [`Connect`] are what a transport is written against.

use std::fmt;
#[cfg(any(feature = "native", feature = "tokio"))]
use std::future::Future;
#[cfg(feature = "native")]
use std::future::poll_fn;
use std::io;
use std::net::SocketAddr;
use std::pin::Pin;
#[cfg(feature = "native")]
use std::pin::pin;
use std::task::{Context, Poll};

pub use turul_rt_core::net::{Connect, Listener};
use turul_rt_core::{BoxFuture, RuntimeHandle};

use crate::Kind;

/// Makes the sockets of one runtime: the current one, from [`Net::current`], or a given one, from
/// [`Runtime::net`](crate::Runtime::net). A Tokio socket is made by a task of its runtime, which must therefore be
/// running: a current-thread runtime runs inside its `block_on`.
///
/// Once the runtime has shut down, binding, connecting, accepting, reading and writing on its sockets fail, those
/// already waiting included, and it makes no more.
#[derive(Clone)]
pub struct Net {
    kind: Kind,
    runtime: RuntimeHandle,
}

impl fmt::Debug for Net {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Net")
            .field("backend", &self.kind)
            .finish_non_exhaustive()
    }
}

impl Net {
    pub(crate) fn new(kind: Kind, runtime: RuntimeHandle) -> Self {
        Self { kind, runtime }
    }

    /// The sockets of the runtime the caller is running on. An error outside a runtime, and on a backend whose sockets
    /// are not in this build.
    pub fn current() -> io::Result<Self> {
        let runtime = RuntimeHandle::try_current()
            .ok_or_else(|| crate::unsupported("no runtime is current".to_owned()))?;
        let kind = Kind::of(&runtime)?;
        Ok(Self::new(kind, runtime))
    }

    /// Runs `making` as a task of this runtime, which Tokio needs: it registers a socket with the runtime whose task
    /// makes it. A caller that gives up drops the scope, which cancels the task. A native socket is registered with no
    /// runtime's reactor, so it is made where it is asked for.
    #[cfg(feature = "tokio")]
    async fn on_runtime<T: Send + 'static>(
        &self,
        making: impl Future<Output = io::Result<T>> + Send + 'static,
    ) -> io::Result<T> {
        let scope = self.runtime.scope();
        scope
            .spawn(making)
            .await
            .map_err(|error| io::Error::other(error.to_string()))?
    }

    /// Polls `making` with this runtime current, so that a native socket is noted as this runtime's. It is registered
    /// with no runtime's reactor, so no task is needed.
    #[cfg(feature = "native")]
    async fn entered<T>(&self, making: impl Future<Output = T>) -> T {
        let mut making = pin!(making);
        poll_fn(|cx| {
            let _entered = self.runtime.enter();
            making.as_mut().poll(cx)
        })
        .await
    }

    /// Binds to `addr`. Port 0 picks a free port, which [`TcpListener::local_addr`] reports.
    pub async fn bind(&self, addr: SocketAddr) -> io::Result<TcpListener> {
        let socket = match self.kind {
            #[cfg(feature = "native")]
            Kind::Native => self
                .entered(turul_rt_native::net::TcpListener::bind(addr))
                .await
                .map(Listening::Native)?,
            #[cfg(feature = "tokio")]
            Kind::Tokio => self
                .on_runtime(turul_rt_tokio::net::TcpListener::bind(addr))
                .await
                .map(Listening::Tokio)?,
        };
        Ok(TcpListener {
            socket,
            runtime: self.runtime.clone(),
        })
    }

    /// Resolves `host` and connects to the first address that accepts.
    pub async fn connect(&self, host: &str, port: u16) -> io::Result<TcpStream> {
        let socket = match self.kind {
            #[cfg(feature = "native")]
            Kind::Native => self
                .entered(turul_rt_native::net::TcpStream::connect(host, port))
                .await
                .map(Connected::Native)?,
            #[cfg(feature = "tokio")]
            Kind::Tokio => self
                .on_runtime({
                    let host = host.to_owned();
                    async move { turul_rt_tokio::net::TcpStream::connect(&host, port).await }
                })
                .await
                .map(Connected::Tokio)?,
        };
        Ok(TcpStream(socket))
    }
}

impl Connect for Net {
    type Io = TcpStream;

    fn connect(&self, host: &str, port: u16) -> BoxFuture<'static, io::Result<TcpStream>> {
        let (net, host) = (self.clone(), host.to_owned());
        Box::pin(async move { net.connect(&host, port).await })
    }

    fn runtime(&self) -> Option<RuntimeHandle> {
        Some(self.runtime.clone())
    }
}

enum Listening {
    #[cfg(feature = "native")]
    Native(turul_rt_native::net::TcpListener),
    #[cfg(feature = "tokio")]
    Tokio(turul_rt_tokio::net::TcpListener),
}

/// A listening TCP socket.
pub struct TcpListener {
    socket: Listening,
    runtime: RuntimeHandle,
}

impl TcpListener {
    /// Binds to `addr` on the current runtime; [`Net::bind`] for another.
    pub async fn bind(addr: SocketAddr) -> io::Result<Self> {
        Net::current()?.bind(addr).await
    }

    /// Waits for the next connection.
    pub async fn accept(&self) -> io::Result<(TcpStream, SocketAddr)> {
        match self.socket {
            #[cfg(feature = "native")]
            Listening::Native(ref listener) => listener
                .accept()
                .await
                .map(|(stream, peer)| (TcpStream(Connected::Native(stream)), peer)),
            #[cfg(feature = "tokio")]
            Listening::Tokio(ref listener) => listener
                .accept()
                .await
                .map(|(stream, peer)| (TcpStream(Connected::Tokio(stream)), peer)),
        }
    }

    /// The address listened on.
    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        match self.socket {
            #[cfg(feature = "native")]
            Listening::Native(ref listener) => listener.local_addr(),
            #[cfg(feature = "tokio")]
            Listening::Tokio(ref listener) => listener.local_addr(),
        }
    }
}

impl Listener for TcpListener {
    type Io = TcpStream;

    fn accept(&self) -> BoxFuture<'_, io::Result<(TcpStream, SocketAddr)>> {
        Box::pin(TcpListener::accept(self))
    }

    fn local_addr(&self) -> io::Result<SocketAddr> {
        TcpListener::local_addr(self)
    }

    fn runtime(&self) -> Option<RuntimeHandle> {
        Some(self.runtime.clone())
    }
}

enum Connected {
    #[cfg(feature = "native")]
    Native(turul_rt_native::net::TcpStream),
    #[cfg(feature = "tokio")]
    Tokio(turul_rt_tokio::net::TcpStream),
}

/// A connected TCP socket, as a `futures-io` byte stream.
pub struct TcpStream(Connected);

impl TcpStream {
    /// Connects on the current runtime; [`Net::connect`] for another.
    pub async fn connect(host: &str, port: u16) -> io::Result<Self> {
        Net::current()?.connect(host, port).await
    }

    /// The address of the other end.
    pub fn peer_addr(&self) -> io::Result<SocketAddr> {
        match self.0 {
            #[cfg(feature = "native")]
            Connected::Native(ref stream) => stream.peer_addr(),
            #[cfg(feature = "tokio")]
            Connected::Tokio(ref stream) => stream.peer_addr(),
        }
    }
}

/// Calls one `futures-io` method on whichever stream this is.
macro_rules! forward {
    ($self:ident, $method:ident($($argument:expr),*)) => {
        match $self.0 {
            #[cfg(feature = "native")]
            Connected::Native(ref mut stream) => Pin::new(stream).$method($($argument),*),
            #[cfg(feature = "tokio")]
            Connected::Tokio(ref mut stream) => Pin::new(stream).$method($($argument),*),
        }
    };
}

impl futures_io::AsyncRead for TcpStream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut [u8],
    ) -> Poll<io::Result<usize>> {
        forward!(self, poll_read(cx, buf))
    }
}

impl futures_io::AsyncWrite for TcpStream {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        forward!(self, poll_write(cx, buf))
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        forward!(self, poll_flush(cx))
    }

    fn poll_close(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        forward!(self, poll_close(cx))
    }
}
