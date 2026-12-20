//! `Listener` and `Connector` for the native backend's sockets.

use std::io;
use std::net::SocketAddr;

use http::Uri;
use turul_rt::BoxFuture;
use turul_rt_native::net::{TcpListener, TcpStream};

use crate::{Connector, Listener};

impl Listener for TcpListener {
    type Io = TcpStream;

    fn accept(&self) -> BoxFuture<'_, io::Result<(TcpStream, SocketAddr)>> {
        Box::pin(TcpListener::accept(self))
    }

    fn local_addr(&self) -> io::Result<SocketAddr> {
        TcpListener::local_addr(self)
    }
}

/// Connects plain TCP to the URI's host and port (80 when the URI has none).
#[derive(Debug, Clone, Copy, Default)]
pub struct NativeConnector;

impl Connector for NativeConnector {
    type Io = TcpStream;

    fn connect(&self, uri: &Uri) -> BoxFuture<'static, io::Result<TcpStream>> {
        let host = uri.host().map(|host| {
            host.trim_start_matches('[')
                .trim_end_matches(']')
                .to_owned()
        });
        let port = uri.port_u16().unwrap_or(80);
        Box::pin(async move {
            let host =
                host.ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "uri has no host"))?;
            TcpStream::connect(&host, port).await
        })
    }
}
