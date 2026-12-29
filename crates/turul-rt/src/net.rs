//! TCP sockets on a runtime's backend, without naming it. A socket belongs to the runtime that made it, whoever polls
//! it. [`Listener`] and [`Connect`] are what a transport is written against.

// A wasm build has no sockets: the socket types have no values there, and what would use one is unreachable.
#![cfg_attr(
    target_arch = "wasm32",
    allow(unreachable_code, unused_variables, unused_mut, dead_code)
)]

use std::fmt;
#[cfg(any(native_backend, tokio_backend))]
use std::future::Future;
#[cfg(native_backend)]
use std::future::poll_fn;
use std::io;
use std::net::SocketAddr;
use std::pin::Pin;
#[cfg(native_backend)]
use std::pin::pin;
use std::task::{Context, Poll};
use std::time::Duration;

pub use turul_rt_core::net::{Connect, DEFAULT_BACKLOG, Listener};
use turul_rt_core::{BoxFuture, RuntimeHandle};

use crate::Kind;

/// The probes that find an idle connection whose other end has gone. Times are whole seconds, rounded up. Where a
/// platform cannot set the interval or the number of probes, its own is used.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TcpKeepalive {
    /// How long a connection is idle before the first probe.
    pub idle: Duration,
    /// The time between probes that go unanswered.
    pub interval: Duration,
    /// How many unanswered probes end the connection.
    pub retries: u32,
}

impl Default for TcpKeepalive {
    fn default() -> Self {
        Self {
            idle: Duration::from_secs(15),
            interval: Duration::from_secs(15),
            retries: 3,
        }
    }
}

/// What a [`Net`] sets on the TCP connections it opens and on those its listeners accept. `None` leaves the operating
/// system's behaviour.
///
/// A user timeout ends a connection whose sent data goes unacknowledged, or cannot be sent, for that long. The second
/// includes a live peer that has stopped reading, so accepted connections have none unless it is asked for. It exists
/// on Linux, Android and Fuchsia and is ignored elsewhere; where it applies, it also decides when unanswered keepalive
/// probes end a connection, in place of their number. Neither covers the time it takes to connect.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TcpOptions {
    /// Keepalive, on connections of both directions. On by default.
    pub keepalive: Option<TcpKeepalive>,
    /// The user timeout of connections this `Net` opens: 30 seconds by default.
    pub connect_user_timeout: Option<Duration>,
    /// The user timeout of connections its listeners accept: none by default.
    pub accept_user_timeout: Option<Duration>,
}

impl Default for TcpOptions {
    fn default() -> Self {
        Self {
            keepalive: Some(TcpKeepalive::default()),
            connect_user_timeout: Some(Duration::from_secs(30)),
            accept_user_timeout: None,
        }
    }
}

/// What a connection's socket reports: [`TcpStream::tcp_options`]. A field is `None` where the platform does not say,
/// and `user_timeout` also where none is set.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AppliedTcpOptions {
    pub keepalive: bool,
    pub idle: Option<Duration>,
    pub interval: Option<Duration>,
    pub retries: Option<u32>,
    pub user_timeout: Option<Duration>,
}

#[cfg(not(target_arch = "wasm32"))]
mod options {
    use std::io;
    use std::time::Duration;

    use socket2::SockRef;

    use super::{AppliedTcpOptions, TcpKeepalive};

    fn whole_seconds(time: Duration) -> Duration {
        Duration::from_secs(time.as_secs() + u64::from(time.subsec_nanos() > 0))
    }

    #[cfg_attr(
        not(any(target_os = "linux", target_os = "android", target_os = "fuchsia")),
        allow(unused_variables)
    )]
    pub(super) fn apply(
        socket: &SockRef<'_>,
        keepalive: Option<TcpKeepalive>,
        user_timeout: Option<Duration>,
    ) -> io::Result<()> {
        if let Some(keepalive) = keepalive {
            let probes = socket2::TcpKeepalive::new().with_time(whole_seconds(keepalive.idle));
            #[cfg(any(
                target_os = "linux",
                target_os = "android",
                target_os = "fuchsia",
                target_os = "freebsd",
                target_os = "netbsd",
                target_os = "macos",
                target_os = "ios",
                target_os = "windows"
            ))]
            let probes = probes
                .with_interval(whole_seconds(keepalive.interval))
                .with_retries(keepalive.retries);
            socket.set_tcp_keepalive(&probes)?;
        }
        #[cfg(any(target_os = "linux", target_os = "android", target_os = "fuchsia"))]
        if user_timeout.is_some() {
            socket.set_tcp_user_timeout(user_timeout)?;
        }
        Ok(())
    }

    pub(super) fn read(socket: &SockRef<'_>) -> io::Result<AppliedTcpOptions> {
        #[allow(unused_mut)]
        let mut applied = AppliedTcpOptions {
            keepalive: socket.keepalive()?,
            idle: None,
            interval: None,
            retries: None,
            user_timeout: None,
        };
        #[cfg(any(
            target_os = "linux",
            target_os = "android",
            target_os = "fuchsia",
            target_os = "freebsd",
            target_os = "netbsd",
            target_os = "macos",
            target_os = "ios",
            target_os = "windows"
        ))]
        {
            applied.idle = Some(socket.tcp_keepalive_time()?);
            applied.interval = Some(socket.tcp_keepalive_interval()?);
            applied.retries = Some(socket.tcp_keepalive_retries()?);
        }
        #[cfg(any(target_os = "linux", target_os = "android", target_os = "fuchsia"))]
        {
            applied.user_timeout = socket.tcp_user_timeout()?;
        }
        Ok(applied)
    }
}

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
    tcp: TcpOptions,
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
        Self {
            kind,
            runtime,
            tcp: TcpOptions::default(),
        }
    }

    /// This `Net` with `options` for the connections it opens and for the listeners it binds from now on.
    #[must_use]
    pub fn with_tcp(mut self, options: TcpOptions) -> Self {
        self.tcp = options;
        self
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
    #[cfg(tokio_backend)]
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
    #[cfg(native_backend)]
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
        self.listener().bind(addr).await
    }

    /// A listener of this runtime with settings of its own.
    pub fn listener(&self) -> ListenerBuilder {
        ListenerBuilder {
            net: self.clone(),
            backlog: DEFAULT_BACKLOG,
        }
    }

    async fn listen(&self, addr: SocketAddr, backlog: u32) -> io::Result<TcpListener> {
        let socket = match self.kind {
            #[cfg(native_backend)]
            Kind::Native => self
                .entered(turul_rt_native::net::TcpListener::bind_with_backlog(
                    addr, backlog,
                ))
                .await
                .map(Listening::Native)?,
            #[cfg(tokio_backend)]
            Kind::Tokio => self
                .on_runtime(turul_rt_tokio::net::TcpListener::bind_with_backlog(
                    addr, backlog,
                ))
                .await
                .map(Listening::Tokio)?,
            #[cfg(target_arch = "wasm32")]
            Kind::Wasm => return Err(no_sockets()),
        };
        Ok(TcpListener {
            socket,
            runtime: self.runtime.clone(),
            tcp: self.tcp,
        })
    }

    /// Resolves `host` and connects to the first address that accepts.
    pub async fn connect(&self, host: &str, port: u16) -> io::Result<TcpStream> {
        let socket = match self.kind {
            #[cfg(native_backend)]
            Kind::Native => self
                .entered(turul_rt_native::net::TcpStream::connect(host, port))
                .await
                .map(Connected::Native)?,
            #[cfg(tokio_backend)]
            Kind::Tokio => self
                .on_runtime({
                    let host = host.to_owned();
                    async move { turul_rt_tokio::net::TcpStream::connect(&host, port).await }
                })
                .await
                .map(Connected::Tokio)?,
            #[cfg(target_arch = "wasm32")]
            Kind::Wasm => return Err(no_sockets()),
        };
        let stream = TcpStream(socket);
        #[cfg(not(target_arch = "wasm32"))]
        options::apply(
            &stream.socket(),
            self.tcp.keepalive,
            self.tcp.connect_user_timeout,
        )?;
        Ok(stream)
    }
}

/// The settings of one listener, from [`Net::listener`].
#[derive(Clone, Debug)]
#[must_use]
pub struct ListenerBuilder {
    net: Net,
    backlog: u32,
}

impl ListenerBuilder {
    /// The connections queued before they are accepted, [`DEFAULT_BACKLOG`] unless set. The system may cap it. It is
    /// no limit on the connections served at once.
    pub fn backlog(mut self, backlog: u32) -> Self {
        self.backlog = backlog;
        self
    }

    /// Binds to `addr`, as [`Net::bind`] does.
    pub async fn bind(self, addr: SocketAddr) -> io::Result<TcpListener> {
        self.net.listen(addr, self.backlog).await
    }
}

#[cfg(target_arch = "wasm32")]
fn no_sockets() -> io::Error {
    crate::unsupported("wasm gives this backend no sockets".to_owned())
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
    #[cfg(native_backend)]
    Native(turul_rt_native::net::TcpListener),
    #[cfg(tokio_backend)]
    Tokio(turul_rt_tokio::net::TcpListener),
}

/// A listening TCP socket.
pub struct TcpListener {
    socket: Listening,
    runtime: RuntimeHandle,
    tcp: TcpOptions,
}

impl TcpListener {
    /// Binds to `addr` on the current runtime; [`Net::bind`] for another.
    pub async fn bind(addr: SocketAddr) -> io::Result<Self> {
        Net::current()?.bind(addr).await
    }

    /// Waits for the next connection.
    pub async fn accept(&self) -> io::Result<(TcpStream, SocketAddr)> {
        #[cfg(not(any(native_backend, tokio_backend)))]
        match self.socket {}
        #[cfg(any(native_backend, tokio_backend))]
        let (stream, peer) = match self.socket {
            #[cfg(native_backend)]
            Listening::Native(ref listener) => listener
                .accept()
                .await
                .map(|(stream, peer)| (TcpStream(Connected::Native(stream)), peer)),
            #[cfg(tokio_backend)]
            Listening::Tokio(ref listener) => listener
                .accept()
                .await
                .map(|(stream, peer)| (TcpStream(Connected::Tokio(stream)), peer)),
        }?;
        // As with the other socket options: a connection that is already dead must not stop the listener.
        #[cfg(any(native_backend, tokio_backend))]
        let _ = options::apply(
            &stream.socket(),
            self.tcp.keepalive,
            self.tcp.accept_user_timeout,
        );
        #[cfg(any(native_backend, tokio_backend))]
        Ok((stream, peer))
    }

    /// The address listened on.
    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        match self.socket {
            #[cfg(native_backend)]
            Listening::Native(ref listener) => listener.local_addr(),
            #[cfg(tokio_backend)]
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
    #[cfg(native_backend)]
    Native(turul_rt_native::net::TcpStream),
    #[cfg(tokio_backend)]
    Tokio(turul_rt_tokio::net::TcpStream),
}

/// A connected TCP socket, as a `futures-io` byte stream.
pub struct TcpStream(Connected);

impl TcpStream {
    /// Connects on the current runtime; [`Net::connect`] for another.
    pub async fn connect(host: &str, port: u16) -> io::Result<Self> {
        Net::current()?.connect(host, port).await
    }

    /// What this connection's socket has of [`TcpOptions`], read from the operating system.
    pub fn tcp_options(&self) -> io::Result<AppliedTcpOptions> {
        #[cfg(not(target_arch = "wasm32"))]
        return options::read(&self.socket());
        #[cfg(target_arch = "wasm32")]
        match self.0 {}
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn socket(&self) -> socket2::SockRef<'_> {
        match self.0 {
            #[cfg(native_backend)]
            Connected::Native(ref stream) => stream.into(),
            #[cfg(tokio_backend)]
            Connected::Tokio(ref stream) => stream.into(),
        }
    }

    /// The address of the other end.
    pub fn peer_addr(&self) -> io::Result<SocketAddr> {
        match self.0 {
            #[cfg(native_backend)]
            Connected::Native(ref stream) => stream.peer_addr(),
            #[cfg(tokio_backend)]
            Connected::Tokio(ref stream) => stream.peer_addr(),
        }
    }
}

/// Calls one `futures-io` method on whichever stream this is.
macro_rules! forward {
    ($self:ident, $method:ident($($argument:expr),*)) => {
        match $self.0 {
            #[cfg(native_backend)]
            Connected::Native(ref mut stream) => Pin::new(stream).$method($($argument),*),
            #[cfg(tokio_backend)]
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
