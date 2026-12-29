//! What a transport needs from a backend's sockets, so that it can be written without naming one. A backend need not
//! implement these.

use std::io;
use std::net::SocketAddr;

use futures_io::{AsyncRead, AsyncWrite};

use crate::{BoxFuture, MaybeSend, MaybeSync, RuntimeHandle};

/// The connections a listener queues before they are accepted, unless its binder chooses otherwise. The system may cap
/// it.
pub const DEFAULT_BACKLOG: u32 = 1024;

/// Accepts connections.
pub trait Listener: MaybeSend + MaybeSync + 'static {
    /// A connection, as a byte stream.
    type Io: AsyncRead + AsyncWrite + Unpin + MaybeSend + 'static;

    /// Waits for the next connection.
    fn accept(&self) -> BoxFuture<'_, io::Result<(Self::Io, SocketAddr)>>;

    /// The address listened on.
    fn local_addr(&self) -> io::Result<SocketAddr>;

    /// The runtime the listener and what it accepts belong to, where they belong to one. A transport runs its tasks
    /// there, and does not pair the listener with another runtime's handle.
    fn runtime(&self) -> Option<RuntimeHandle> {
        None
    }
}

/// Opens connections.
pub trait Connect: MaybeSend + MaybeSync + 'static {
    /// A connection, as a byte stream.
    type Io: AsyncRead + AsyncWrite + Unpin + MaybeSend + 'static;

    /// Connects to the first address of `host` that accepts on `port`.
    fn connect(&self, host: &str, port: u16) -> BoxFuture<'static, io::Result<Self::Io>>;

    /// The runtime the connections belong to, where they belong to one.
    fn runtime(&self) -> Option<RuntimeHandle> {
        None
    }
}
