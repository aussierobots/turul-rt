use std::fmt;
use std::future::Future;
use std::net::SocketAddr;

use turul_rt::{CancellationToken, CancelledFuture, Instant, JoinHandle, MaybeSend, ScopeHandle};

/// Identifies a request within a server.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RequestId(pub u64);

impl fmt::Display for RequestId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// What a host tells a handler about one request.
///
/// The host owns the request's task scope and lends it: tasks spawned through [`RequestContext::spawn`] are
/// cancelled when the request ends or the client goes away, and a handler that returns while such tasks feed a
/// streaming body does not cancel them.
#[derive(Clone)]
#[non_exhaustive]
pub struct RequestContext {
    pub request_id: RequestId,
    /// Bounds the time until the response head is produced; a streaming body is not subject to it.
    pub deadline: Option<Instant>,
    pub remote_addr: Option<SocketAddr>,
    scope: ScopeHandle,
    shutdown: CancellationToken,
}

impl RequestContext {
    /// Hosts build contexts; handlers receive them.
    pub fn new(
        request_id: RequestId,
        scope: ScopeHandle,
        shutdown: CancellationToken,
        deadline: Option<Instant>,
        remote_addr: Option<SocketAddr>,
    ) -> Self {
        Self {
            request_id,
            deadline,
            remote_addr,
            scope,
            shutdown,
        }
    }

    /// Spawns a task owned by the request.
    pub fn spawn<F>(&self, future: F) -> JoinHandle<F::Output>
    where
        F: Future + MaybeSend + 'static,
        F::Output: MaybeSend + 'static,
    {
        self.scope.spawn(future)
    }

    /// Completes when the request is cancelled: the client went away, the deadline passed, or shutdown ran out of
    /// grace.
    pub fn cancelled(&self) -> CancelledFuture {
        self.scope.cancelled()
    }

    /// Cancelled when the host begins shutting down. A long-lived stream watches it and ends cleanly.
    pub fn shutdown(&self) -> &CancellationToken {
        &self.shutdown
    }
}

impl fmt::Debug for RequestContext {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RequestContext")
            .field("request_id", &self.request_id)
            .field("deadline", &self.deadline)
            .field("remote_addr", &self.remote_addr)
            .finish_non_exhaustive()
    }
}
