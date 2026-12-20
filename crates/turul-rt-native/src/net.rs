//! TCP sockets on `async-io`, as `futures-io` streams.

use std::io;
use std::net::{SocketAddr, ToSocketAddrs};
use std::pin::Pin;
use std::task::{Context, Poll};

use async_io::Async;

/// A listening TCP socket.
pub struct TcpListener(Async<std::net::TcpListener>);

impl TcpListener {
    /// Binds to `addr`. Port 0 picks a free port, which [`TcpListener::local_addr`] reports.
    pub async fn bind(addr: SocketAddr) -> io::Result<Self> {
        Async::<std::net::TcpListener>::bind(addr).map(Self)
    }

    /// Waits for the next connection.
    pub async fn accept(&self) -> io::Result<(TcpStream, SocketAddr)> {
        let (stream, peer) = self.0.accept().await?;
        // A peer that has already reset the connection makes this fail on some platforms; the connection is then
        // dead, and one such client must not stop the listener.
        let _ = stream.get_ref().set_nodelay(true);
        Ok((TcpStream(stream), peer))
    }

    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        self.0.get_ref().local_addr()
    }
}

/// A connected TCP socket.
pub struct TcpStream(Async<std::net::TcpStream>);

impl TcpStream {
    /// Resolves `host` and connects to the first address that accepts. An IP literal is not resolved.
    pub async fn connect(host: &str, port: u16) -> io::Result<Self> {
        let addresses = match host.parse::<std::net::IpAddr>() {
            Ok(ip) => vec![SocketAddr::new(ip, port)],
            Err(_) => resolve(host.to_owned(), port).await?,
        };
        let mut last = io::Error::new(io::ErrorKind::NotFound, "the host resolved to no address");
        for address in addresses {
            match Async::<std::net::TcpStream>::connect(address).await {
                Ok(stream) => {
                    stream.get_ref().set_nodelay(true)?;
                    return Ok(Self(stream));
                }
                Err(error) => last = error,
            }
        }
        Err(last)
    }

    pub fn peer_addr(&self) -> io::Result<SocketAddr> {
        self.0.get_ref().peer_addr()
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

impl futures_io::AsyncRead for TcpStream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut [u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.0).poll_read(cx, buf)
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
        Pin::new(&mut self.0).poll_close(cx)
    }
}
