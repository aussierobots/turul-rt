//! TCP sockets on tokio's reactor, as `futures_io` byte streams, so the same transport code runs over them as over any
//! other backend's sockets. The tokio types stay private.

use std::future::{Future, poll_fn};
use std::io;
use std::net::SocketAddr;
use std::pin::{Pin, pin};
use std::task::{Context, Poll};

use tokio::io::{AsyncRead as _, AsyncWrite as _, ReadBuf};
use turul_rt_core::net::DEFAULT_BACKLOG;

/// A listening TCP socket. Must be created inside a task of this backend; it and what it accepts belong to that task's
/// runtime, whoever accepts.
pub struct TcpListener {
    listener: tokio::net::TcpListener,
    /// The runtime it was bound on.
    runtime: tokio::runtime::Handle,
}

impl TcpListener {
    /// Binds to `addr`. Port 0 picks a free port, which [`TcpListener::local_addr`] reports.
    pub async fn bind(addr: SocketAddr) -> io::Result<Self> {
        Self::bind_with_backlog(addr, DEFAULT_BACKLOG).await
    }

    /// [`TcpListener::bind`], queueing at most `backlog` connections that have not been accepted.
    pub async fn bind_with_backlog(addr: SocketAddr, backlog: u32) -> io::Result<Self> {
        let listener = tokio::net::TcpListener::bind(addr).await?;
        socket2::SockRef::from(&listener).listen(i32::try_from(backlog).unwrap_or(i32::MAX))?;
        Ok(Self {
            listener,
            runtime: tokio::runtime::Handle::current(),
        })
    }

    /// Waits for the next connection.
    pub async fn accept(&self) -> io::Result<(TcpStream, SocketAddr)> {
        // Tokio registers an accepted socket with the runtime that is polling, so each poll is made in the listener's.
        // Its `accept` keeps every waiter, where `poll_accept` keeps only the latest.
        let mut accepting = pin!(self.listener.accept());
        let (stream, peer) = poll_fn(|cx| {
            let _entered = self.runtime.enter();
            accepting.as_mut().poll(cx)
        })
        .await?;
        // A peer that has already reset the connection makes this fail on some platforms; the connection is then
        // dead, and one such client must not stop the listener.
        let _ = stream.set_nodelay(true);
        Ok((TcpStream(stream), peer))
    }

    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        self.listener.local_addr()
    }
}

/// A connected TCP socket.
pub struct TcpStream(tokio::net::TcpStream);

impl TcpStream {
    /// Resolves `host` and connects to the first address that accepts.
    pub async fn connect(host: &str, port: u16) -> io::Result<Self> {
        let stream = tokio::net::TcpStream::connect((host, port)).await?;
        stream.set_nodelay(true)?;
        Ok(Self(stream))
    }

    pub fn peer_addr(&self) -> io::Result<SocketAddr> {
        self.0.peer_addr()
    }
}

#[cfg(unix)]
impl std::os::fd::AsFd for TcpStream {
    fn as_fd(&self) -> std::os::fd::BorrowedFd<'_> {
        self.0.as_fd()
    }
}

#[cfg(windows)]
impl std::os::windows::io::AsSocket for TcpStream {
    fn as_socket(&self) -> std::os::windows::io::BorrowedSocket<'_> {
        self.0.as_socket()
    }
}

impl futures_io::AsyncRead for TcpStream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut [u8],
    ) -> Poll<io::Result<usize>> {
        let mut read_buf = ReadBuf::new(buf);
        match Pin::new(&mut self.0).poll_read(cx, &mut read_buf) {
            Poll::Ready(Ok(())) => Poll::Ready(Ok(read_buf.filled().len())),
            Poll::Ready(Err(error)) => Poll::Ready(Err(error)),
            Poll::Pending => Poll::Pending,
        }
    }
}

impl futures_io::AsyncWrite for TcpStream {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.0).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.0).poll_flush(cx)
    }

    fn poll_close(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.0).poll_shutdown(cx)
    }
}
