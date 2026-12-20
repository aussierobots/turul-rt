use std::convert::Infallible;
use std::future::{Future, poll_fn};
use std::io;
use std::net::SocketAddr;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::pin::{Pin, pin};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::task::{Context, Poll};
use std::time::Duration;

use bytes::Bytes;
use event_listener::Event;
use futures_io::{AsyncRead, AsyncWrite};
use http::{Request, Response, StatusCode, header};
use http_body::{Frame, SizeHint};
use hyper::body::Incoming;
use hyper::server::conn::http1;
use turul_rt::{BoxFuture, CancellationToken, JoinHandle, RuntimeHandle, ScopeHandle, TaskScope};

use super::bridge::Io;
use super::race::{Either, race};
use super::timer::RuntimeTimer;
use crate::{Body, BodyError, Handler, Limits, Listener, RequestContext, RequestId};

/// How a server behaves. The defaults suit a server behind a front end.
#[derive(Debug, Clone, Copy)]
pub struct Config {
    pub limits: Limits,
    /// Time allowed until a handler has produced its response head, after which the server answers 503. `None`
    /// leaves the handler unbounded.
    pub request_timeout: Option<Duration>,
    /// Time allowed for a client to send a request head after connecting or after its previous response.
    pub header_read_timeout: Option<Duration>,
    pub keep_alive: bool,
    /// The most connections served at once. A connection that arrives while the server is at the limit is accepted
    /// and closed at once, so it holds no descriptor for long and its client sees the close, not a status; one that
    /// arrives with `limit - 1` connections served is served. `Some(0)` serves none and `None` leaves the count
    /// unbounded. Rejected connections are not counted, and a place freed by a closing connection is taken again.
    ///
    /// The default, 1,024, is chosen, not measured: each connection holds up to 64 KiB of scratch buffer besides
    /// hyper's own buffers, so the scratch buffers alone come to at most 64 MiB at the cap. Raise it with the
    /// process's descriptor limit, which must stay above it, or accepts fail with a descriptor error and are retried.
    pub max_connections: Option<usize>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            limits: Limits::default(),
            request_timeout: Some(Duration::from_secs(30)),
            header_read_timeout: Some(Duration::from_secs(30)),
            keep_alive: true,
            max_connections: Some(1024),
        }
    }
}

struct Shared {
    runtime: RuntimeHandle,
    config: Config,
    scope: ScopeHandle,
    shutdown: CancellationToken,
    connections: AtomicUsize,
    idle: Event,
    next_request: AtomicU64,
}

impl Shared {
    /// The accept loop is the only place a connection is added, so a count read here cannot rise before the connection
    /// is counted.
    fn at_capacity(&self) -> bool {
        self.config
            .max_connections
            .is_some_and(|limit| self.connections.load(Ordering::SeqCst) >= limit)
    }
}

/// Counts a connection while it lives.
struct Connection(Arc<Shared>);

impl Drop for Connection {
    fn drop(&mut self) {
        if self.0.connections.fetch_sub(1, Ordering::SeqCst) == 1 {
            self.0.idle.notify(usize::MAX);
        }
    }
}

/// A running HTTP/1.1 server. Dropping it stops it at once; [`Server::shutdown`] stops it gracefully.
pub struct Server {
    local_addr: SocketAddr,
    shared: Arc<Shared>,
    scope: TaskScope,
    /// The accept loop's result is read once, by `failed` or by `shutdown`; `None` once it has been.
    accept: Option<JoinHandle<io::Result<()>>>,
}

impl Server {
    /// Starts serving `listener` with `handler` on `runtime`.
    pub fn bind<L: Listener, H: Handler>(
        listener: L,
        handler: H,
        config: Config,
        runtime: &RuntimeHandle,
    ) -> io::Result<Server> {
        let local_addr = listener.local_addr()?;
        let scope = runtime.scope();
        let shared = Arc::new(Shared {
            runtime: runtime.clone(),
            config,
            scope: scope.handle(),
            shutdown: CancellationToken::new(),
            connections: AtomicUsize::new(0),
            idle: Event::new(),
            next_request: AtomicU64::new(1),
        });
        let accept = scope.spawn(accept_loop(
            listener,
            Arc::new(handler),
            Arc::clone(&shared),
        ));
        Ok(Server {
            local_addr,
            shared,
            scope,
            accept: Some(accept),
        })
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    /// Resolves with the error that ended the accept loop, which only a fatal accept error does. The error is delivered
    /// once: a later call, and a call after a panic in `accept`, never resolve.
    pub async fn failed(&mut self) -> io::Error {
        if let Some(accept) = self.accept.as_mut() {
            let ended = accept.await;
            self.accept = None;
            if let Ok(Err(error)) = ended {
                return error;
            }
        }
        std::future::pending().await
    }

    /// Stops accepting, lets requests in flight finish for up to `grace`, then cancels what is left. Streams that
    /// watch [`RequestContext::shutdown`] end at once.
    pub async fn shutdown(mut self, grace: Duration) {
        let shared = &self.shared;
        shared.shutdown.cancel();
        // The accept loop owns the listener; once it has ended no new connection is accepted or left in the backlog.
        if let Some(accept) = self.accept.as_mut() {
            let _ = accept.await;
        }
        let deadline = shared.runtime.now() + grace;
        loop {
            if shared.connections.load(Ordering::SeqCst) == 0 {
                break;
            }
            let listener = shared.idle.listen();
            if shared.connections.load(Ordering::SeqCst) == 0 {
                break;
            }
            if let Either::Second(()) = race(listener, shared.runtime.sleep_until(deadline)).await {
                break;
            }
        }
        self.scope.cancel();
    }
}

/// Whether an accept error is the connection's, or a passing shortage, and the loop carries on.
fn retryable(error: &io::Error) -> bool {
    use io::ErrorKind::*;
    matches!(
        error.kind(),
        ConnectionAborted | ConnectionReset | Interrupted | WouldBlock | TimedOut
    ) || matches!(error.raw_os_error(), Some(23 | 24))
}

async fn accept_loop<L: Listener, H: Handler>(
    listener: L,
    handler: Arc<H>,
    shared: Arc<Shared>,
) -> io::Result<()> {
    loop {
        let accepted = match race(shared.shutdown.cancelled(), listener.accept()).await {
            Either::First(()) => return Ok(()),
            Either::Second(accepted) => accepted,
        };
        match accepted {
            Ok((io, _)) if shared.at_capacity() => drop(io),
            Ok((io, peer)) => {
                shared.connections.fetch_add(1, Ordering::SeqCst);
                let counted = Connection(Arc::clone(&shared));
                shared.scope.spawn(serve(
                    io,
                    peer,
                    Arc::clone(&handler),
                    Arc::clone(&shared),
                    counted,
                ));
            }
            Err(error) if retryable(&error) => {
                shared
                    .runtime
                    .sleep_until(shared.runtime.now() + Duration::from_millis(50))
                    .await;
            }
            Err(error) => return Err(error),
        }
    }
}

async fn serve<I, H>(
    io: I,
    peer: SocketAddr,
    handler: Arc<H>,
    shared: Arc<Shared>,
    _counted: Connection,
) where
    I: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    H: Handler,
{
    let abort = CancellationToken::new();
    let limits = shared.config.limits;
    let service = Service {
        handler,
        shared: Arc::clone(&shared),
        peer,
        abort: abort.clone(),
    };
    let connection = http1::Builder::new()
        .timer(RuntimeTimer(shared.runtime.clone()))
        .header_read_timeout(shared.config.header_read_timeout)
        .max_headers(limits.max_headers)
        .max_header_size(limits.max_header_bytes)
        .keep_alive(shared.config.keep_alive)
        .serve_connection(Io::new(io), service);
    let mut connection = pin!(connection);
    let mut shutdown = pin!(shared.shutdown.cancelled());
    let mut aborted = pin!(abort.cancelled());
    let mut shutting_down = false;
    // An error here is the client's (reset, malformed request) and has no one to report to.
    let _ = poll_fn(|cx| {
        if !shutting_down && shutdown.as_mut().poll(cx).is_ready() {
            shutting_down = true;
            connection.as_mut().graceful_shutdown();
        }
        if aborted.as_mut().poll(cx).is_ready() {
            return Poll::Ready(Ok(()));
        }
        connection.as_mut().poll(cx)
    })
    .await;
}

struct Service<H> {
    handler: Arc<H>,
    shared: Arc<Shared>,
    peer: SocketAddr,
    abort: CancellationToken,
}

type ServiceFuture = Pin<Box<dyn Future<Output = Result<Response<Guarded>, Infallible>> + Send>>;

impl<H: Handler> hyper::service::Service<Request<Incoming>> for Service<H> {
    type Response = Response<Guarded>;
    type Error = Infallible;
    type Future = ServiceFuture;

    fn call(&self, request: Request<Incoming>) -> Self::Future {
        let handler = Arc::clone(&self.handler);
        let shared = Arc::clone(&self.shared);
        let abort = self.abort.clone();
        let peer = self.peer;
        Box::pin(async move { Ok(respond(handler, shared, abort, peer, request).await) })
    }
}

fn status_response(status: StatusCode, scope: Arc<TaskScope>) -> Response<Guarded> {
    let mut response = Response::new(Guarded {
        body: Body::empty(),
        _scope: scope,
    });
    *response.status_mut() = status;
    response
}

async fn respond<H: Handler>(
    handler: Arc<H>,
    shared: Arc<Shared>,
    abort: CancellationToken,
    peer: SocketAddr,
    request: Request<Incoming>,
) -> Response<Guarded> {
    // The scope lives while the request does: this future, and then the response body, hold it. When hyper drops
    // them because the client went away, the last drop cancels everything spawned on it.
    let scope = Arc::new(shared.scope.child());
    let limits = shared.config.limits;
    let declared = request
        .headers()
        .get(header::CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<usize>().ok());
    if declared.is_some_and(|length| length > limits.max_body_bytes) {
        return status_response(StatusCode::PAYLOAD_TOO_LARGE, scope);
    }
    let deadline = shared
        .config
        .request_timeout
        .map(|timeout| shared.runtime.now() + timeout);
    let (parts, incoming) = request.into_parts();
    let body = Body::wrap(Wire(incoming)).limited(limits.max_body_bytes);
    let context = RequestContext::new(
        RequestId(shared.next_request.fetch_add(1, Ordering::Relaxed)),
        scope.handle(),
        // A child: a handler may cancel what it is given, and that must not stop the server.
        shared.shutdown.child_token(),
        deadline,
        Some(peer),
    );
    let handled = Contained::new(&*handler, Request::from_parts(parts, body), context);
    let response = match deadline {
        Some(deadline) => match race(handled, shared.runtime.sleep_until(deadline)).await {
            Either::First(response) => response,
            Either::Second(()) => return status_response(StatusCode::SERVICE_UNAVAILABLE, scope),
        },
        None => handled.await,
    };
    // The head has not been sent, so a handler that panicked can still be answered.
    let Some(response) = response else {
        return status_response(StatusCode::INTERNAL_SERVER_ERROR, scope);
    };
    let (parts, body) = response.into_parts();
    if let Some(failed) = body.failure_signal() {
        // A producer that fails its body has a client that stopped reading; hyper is not polling the body and has no
        // write timeout, so the connection is dropped here.
        scope.handle().spawn(async move {
            failed.cancelled().await;
            abort.cancel();
        });
    }
    Response::from_parts(
        parts,
        Guarded {
            body,
            _scope: scope,
        },
    )
}

/// A handler's future with its panics contained: one that panics, while being called or while being polled, ends with
/// `None` and is dropped, and nothing else is affected.
struct Contained(Option<BoxFuture<'static, Response<Body>>>);

impl Contained {
    fn new<H: Handler>(handler: &H, request: Request<Body>, context: RequestContext) -> Self {
        Self(catch_unwind(AssertUnwindSafe(|| handler.handle(request, context))).ok())
    }
}

impl Future for Contained {
    type Output = Option<Response<Body>>;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let Some(future) = self.0.as_mut() else {
            return Poll::Ready(None);
        };
        match catch_unwind(AssertUnwindSafe(|| future.as_mut().poll(cx))) {
            Ok(Poll::Pending) => Poll::Pending,
            Ok(Poll::Ready(response)) => {
                self.0 = None;
                Poll::Ready(Some(response))
            }
            Err(_) => {
                self.0 = None;
                Poll::Ready(None)
            }
        }
    }
}

/// hyper's request body, as a turul body.
struct Wire(Incoming);

impl http_body::Body for Wire {
    type Data = Bytes;
    type Error = BodyError;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, BodyError>>> {
        Pin::new(&mut self.0)
            .poll_frame(cx)
            .map_err(|error| BodyError::Source(Box::new(error)))
    }

    fn is_end_stream(&self) -> bool {
        self.0.is_end_stream()
    }

    fn size_hint(&self) -> SizeHint {
        self.0.size_hint()
    }
}

/// A response body that keeps the request's scope open until the body ends or is dropped.
struct Guarded {
    body: Body,
    _scope: Arc<TaskScope>,
}

impl http_body::Body for Guarded {
    type Data = Bytes;
    type Error = BodyError;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, BodyError>>> {
        Pin::new(&mut self.body).poll_frame(cx)
    }

    fn is_end_stream(&self) -> bool {
        self.body.is_end_stream()
    }

    fn size_hint(&self) -> SizeHint {
        self.body.size_hint()
    }
}

#[cfg(test)]
mod tests {
    use super::Config;

    #[test]
    fn a_server_is_bounded_by_default() {
        assert_eq!(Config::default().max_connections, Some(1024));
    }
}
