use std::io;
use std::net::SocketAddr;

use futures_io::{AsyncRead, AsyncWrite};
use http::Uri;
use turul_rt::{BoxFuture, MaybeSend, MaybeSync};

/// Accepts connections. `accept` takes `&self`, so several accept loops may share one listener.
pub trait Listener: MaybeSend + MaybeSync + 'static {
    type Io: AsyncRead + AsyncWrite + Unpin + MaybeSend + 'static;

    fn accept(&self) -> BoxFuture<'_, io::Result<(Self::Io, SocketAddr)>>;

    fn local_addr(&self) -> io::Result<SocketAddr>;
}

/// Opens a connection to the authority of `uri`. It sees the scheme, so one client can serve plain and TLS
/// connections through one connector.
pub trait Connector: MaybeSend + MaybeSync + 'static {
    type Io: AsyncRead + AsyncWrite + Unpin + MaybeSend + 'static;

    fn connect(&self, uri: &Uri) -> BoxFuture<'static, io::Result<Self::Io>>;
}
