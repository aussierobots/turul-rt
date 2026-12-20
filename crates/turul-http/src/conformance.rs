//! Executable transport contract: the checks every [`Transport`] must pass, run over real connections. A backend's
//! tests run [`CHECKS`] with its own sockets, so the HTTP server and client are judged by one list.

use std::future::{Future, pending, poll_fn};
use std::io;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::task::{Context, Poll};
use std::time::Duration;

use bytes::Bytes;
use futures_io::{AsyncRead, AsyncWrite};
use http::{Method, Request, Response, StatusCode, Uri};
use http_body::{Body as _, Frame};
use turul_rt::{BoxFuture, CancellationToken, RuntimeHandle};

use crate::Listener;
use crate::hyper::{ClientConfig, Config, Server};
use crate::{Body, BodyError, Handler, HttpClient, HttpError, Limits, RequestContext, SendOptions};

/// A byte stream the checks write to and read from directly.
pub trait RawIo: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> RawIo for T {}

/// What a backend supplies: a runtime, and a server, a client and raw connections over its sockets.
pub trait Transport: Send + Sync {
    fn runtime(&self) -> RuntimeHandle;
    /// Starts a server on an ephemeral loopback port.
    fn serve(&self, handler: Arc<dyn Handler>, config: Config)
    -> BoxFuture<'_, io::Result<Server>>;
    fn client(&self, config: ClientConfig) -> Arc<dyn HttpClient>;
    fn connect(&self, addr: SocketAddr) -> BoxFuture<'static, io::Result<Box<dyn RawIo>>>;
}

/// One transport check: a name for reports and the check itself.
pub struct Check {
    pub name: &'static str,
    pub run: for<'a> fn(&'a dyn Transport) -> BoxFuture<'a, ()>,
}

macro_rules! checks {
    ($($check:ident),+ $(,)?) => {
        &[$(Check { name: stringify!($check), run: |transport| Box::pin($check(transport)) }),+]
    };
}

pub const CHECKS: &[Check] = checks![
    request_and_response,
    streaming_echo_larger_than_the_channel,
    stream_producer_outlives_the_handler,
    back_pressure_reaches_the_producer,
    disconnect_cancels_the_request,
    deadline_answers_503,
    body_and_header_limits,
    graceful_shutdown_completes_requests_in_flight,
    shutdown_grace_expiry_cancels_what_is_left,
    shutdown_ends_watching_streams,
    shutdown_closes_the_listener,
    many_concurrent_connections,
    pool_reuses_connections,
    client_deadline_and_cancel,
    disconnect_before_dispatch,
    request_and_close_arrive_together,
    disconnect_during_handler,
    disconnect_during_request_body,
    disconnect_during_response_stream,
    disconnect_leaves_work_outside_the_request_running,
    handler_panic_answers_500_and_the_server_keeps_serving,
    panic_after_the_head_is_sent_ends_only_that_connection,
    a_handler_cannot_cancel_the_servers_shutdown,
    connection_cap_rejects_the_excess_and_recovers,
    connection_cap_boundaries,
    shutdown_after_a_failed_accept_returns,
    client_reads_the_whole_body_of_a_closing_response,
];

// ---- The server under test.

#[derive(Default)]
struct State {
    started: AtomicUsize,
    dropped: AtomicUsize,
    sent_bytes: AtomicUsize,
    producer_done: AtomicBool,
    durable_release: AtomicBool,
    durable_done: AtomicBool,
    durable_ticks: AtomicUsize,
    upload_complete: AtomicBool,
}

struct Guard(Arc<State>);

impl Drop for Guard {
    fn drop(&mut self) {
        self.0.dropped.fetch_add(1, Ordering::SeqCst);
    }
}

struct DoneOnDrop(Arc<State>);

impl Drop for DoneOnDrop {
    fn drop(&mut self) {
        self.0.producer_done.store(true, Ordering::SeqCst);
    }
}

fn respond(status: StatusCode, body: impl Into<Body>) -> Response<Body> {
    let mut response = Response::new(body.into());
    *response.status_mut() = status;
    response
}

/// A body that yields one frame, then waits once so the server flushes the head and that frame, then panics.
struct PanicsAfterTheHead(u8);

impl http_body::Body for PanicsAfterTheHead {
    type Data = Bytes;
    type Error = BodyError;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, BodyError>>> {
        self.0 += 1;
        match self.0 {
            1 => Poll::Ready(Some(Ok(Frame::data(Bytes::from_static(b"partial"))))),
            2 => {
                cx.waker().wake_by_ref();
                Poll::Pending
            }
            _ => panic!("body failed on purpose"),
        }
    }
}

/// Panics while being called, before there is a future to poll, and otherwise defers to the handler it wraps.
struct PanicsOnCall(Arc<dyn Handler>);

impl Handler for PanicsOnCall {
    fn handle(
        &self,
        request: Request<Body>,
        cx: RequestContext,
    ) -> BoxFuture<'static, Response<Body>> {
        assert!(
            request.uri().path() != "/panic-call",
            "handler failed on purpose when called"
        );
        self.0.handle(request, cx)
    }
}

/// A listener whose accept fails with an error the server does not retry.
struct FailingListener;

/// The connection type of a listener that never accepts one.
struct NoIo;

impl AsyncRead for NoIo {
    fn poll_read(
        self: Pin<&mut Self>,
        _: &mut Context<'_>,
        _: &mut [u8],
    ) -> Poll<io::Result<usize>> {
        Poll::Ready(Err(io::Error::other("no connection")))
    }
}

impl AsyncWrite for NoIo {
    fn poll_write(self: Pin<&mut Self>, _: &mut Context<'_>, _: &[u8]) -> Poll<io::Result<usize>> {
        Poll::Ready(Err(io::Error::other("no connection")))
    }

    fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }

    fn poll_close(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }
}

impl Listener for FailingListener {
    type Io = NoIo;

    fn accept(&self) -> BoxFuture<'_, io::Result<(NoIo, SocketAddr)>> {
        Box::pin(async { Err(io::Error::other("accept failed on purpose")) })
    }

    fn local_addr(&self) -> io::Result<SocketAddr> {
        Ok(([127, 0, 0, 1], 0).into())
    }
}

fn handler(state: Arc<State>, limits: Limits) -> Arc<dyn Handler> {
    Arc::new(move |request: Request<Body>, cx: RequestContext| {
        let state = Arc::clone(&state);
        async move {
            let path = request.uri().path().to_owned();
            let segment = path.rsplit('/').next().unwrap_or("").to_owned();
            let route = path.trim_start_matches('/').split('/').next().unwrap_or("");
            match route {
                "hello" => respond(StatusCode::OK, "hello"),
                "status" => {
                    let mut response = respond(StatusCode::IM_A_TEAPOT, "short and stout");
                    response
                        .headers_mut()
                        .insert("x-test", "yes".parse().unwrap());
                    response
                }
                "echo" => {
                    let (sender, body) = Body::channel(4, limits.max_frame_bytes);
                    let mut input = request.into_body();
                    cx.spawn(async move {
                        while let Some(frame) =
                            poll_fn(|c| Pin::new(&mut input).poll_frame(c)).await
                        {
                            let Ok(frame) = frame else { return };
                            if let Ok(data) = frame.into_data()
                                && sender.send(data).await.is_err()
                            {
                                return;
                            }
                        }
                    });
                    respond(StatusCode::OK, body)
                }
                "collect" => match request.into_body().collect(limits.max_body_bytes).await {
                    Ok(bytes) => respond(StatusCode::OK, bytes.len().to_string()),
                    Err(BodyError::TooLarge { .. }) => {
                        respond(StatusCode::PAYLOAD_TOO_LARGE, Body::empty())
                    }
                    Err(_) => respond(StatusCode::BAD_REQUEST, Body::empty()),
                },
                "upload" => {
                    let _guard = Guard(Arc::clone(&state));
                    state.started.fetch_add(1, Ordering::SeqCst);
                    if request
                        .into_body()
                        .collect(limits.max_body_bytes)
                        .await
                        .is_ok()
                    {
                        state.upload_complete.store(true, Ordering::SeqCst);
                    }
                    respond(StatusCode::OK, Body::empty())
                }
                "pending" => {
                    let _guard = Guard(Arc::clone(&state));
                    state.started.fetch_add(1, Ordering::SeqCst);
                    pending().await
                }
                "watch" => {
                    state.started.fetch_add(1, Ordering::SeqCst);
                    let guard = Guard(Arc::clone(&state));
                    cx.spawn(async move {
                        let _guard = guard;
                        pending::<()>().await;
                    });
                    let _guard = Guard(Arc::clone(&state));
                    pending().await
                }
                "panic" => panic!("handler failed on purpose"),
                "panic-late" => {
                    let _guard = Guard(Arc::clone(&state));
                    let owned = Guard(Arc::clone(&state));
                    cx.spawn(async move {
                        let _owned = owned;
                        pending::<()>().await;
                    });
                    state.started.fetch_add(1, Ordering::SeqCst);
                    let runtime = RuntimeHandle::current();
                    runtime
                        .sleep_until(runtime.now() + Duration::from_millis(5))
                        .await;
                    panic!("handler failed on purpose after yielding")
                }
                "panic-body" => respond(StatusCode::OK, Body::wrap(PanicsAfterTheHead(0))),
                "panic-producer" => {
                    let (sender, body) = Body::channel(2, limits.max_frame_bytes);
                    cx.spawn(async move {
                        let _ = sender.send(Bytes::from_static(b"partial")).await;
                        panic!("producer failed on purpose");
                    });
                    respond(StatusCode::OK, body)
                }
                "cancel-shutdown" => {
                    cx.shutdown().cancel();
                    respond(StatusCode::OK, "cancelled")
                }
                "peer" => respond(
                    StatusCode::OK,
                    cx.remote_addr.map_or(0, |addr| addr.port()).to_string(),
                ),
                "stream" => {
                    // The handler returns at once; the task on the request scope feeds the body afterwards.
                    let (sender, body) = Body::channel(2, limits.max_frame_bytes);
                    let runtime = RuntimeHandle::current();
                    cx.spawn(async move {
                        for index in 0..5u8 {
                            runtime
                                .sleep_until(runtime.now() + Duration::from_millis(20))
                                .await;
                            if sender.send(Bytes::from(vec![index; 1024])).await.is_err() {
                                return;
                            }
                        }
                    });
                    respond(StatusCode::OK, body)
                }
                "durable" => {
                    // Work handed to the runtime, outside the request: a disconnect must not cancel it.
                    let work = Arc::clone(&state);
                    let runtime = RuntimeHandle::current();
                    runtime.spawn({
                        let runtime = runtime.clone();
                        async move {
                            while !work.durable_release.load(Ordering::SeqCst) {
                                work.durable_ticks.fetch_add(1, Ordering::SeqCst);
                                runtime
                                    .sleep_until(runtime.now() + Duration::from_millis(5))
                                    .await;
                            }
                            work.durable_done.store(true, Ordering::SeqCst);
                        }
                    });
                    // Work on the request scope, which a disconnect does cancel.
                    let guard = Guard(Arc::clone(&state));
                    cx.spawn(async move {
                        let _guard = guard;
                        pending::<()>().await;
                    });
                    let _guard = Guard(Arc::clone(&state));
                    state.started.fetch_add(1, Ordering::SeqCst);
                    pending().await
                }
                "big" | "close-big" => {
                    let (sender, body) = Body::channel(2, limits.max_frame_bytes);
                    let total: usize = segment.parse().unwrap_or(1) * 1024 * 1024;
                    cx.spawn(async move {
                        // Set when the producer ends, whether it finished or was cancelled with the request.
                        let _done = DoneOnDrop(Arc::clone(&state));
                        let mut sent = 0;
                        while sent < total {
                            let chunk = Bytes::from(vec![7u8; 64 * 1024]);
                            if sender.send(chunk).await.is_err() {
                                break;
                            }
                            sent += 64 * 1024;
                            state.sent_bytes.store(sent, Ordering::SeqCst);
                        }
                    });
                    let mut response = respond(StatusCode::OK, body);
                    if route == "close-big" {
                        response
                            .headers_mut()
                            .insert("connection", "close".parse().unwrap());
                    }
                    response
                }
                "sleep" => {
                    state.started.fetch_add(1, Ordering::SeqCst);
                    let runtime = RuntimeHandle::current();
                    let millis: u64 = segment.parse().unwrap_or(0);
                    runtime
                        .sleep_until(runtime.now() + Duration::from_millis(millis))
                        .await;
                    respond(StatusCode::OK, "slept")
                }
                "idle-stream" => {
                    let (_sender, body) = Body::channel(2, limits.max_frame_bytes);
                    // The sender is dropped at once, which would end the body; park it on the scope instead.
                    let (sender, body2) = Body::channel(2, limits.max_frame_bytes);
                    drop(body);
                    cx.spawn(async move {
                        sender.closed().await;
                    });
                    respond(StatusCode::OK, body2.until(cx.shutdown()))
                }
                _ => respond(StatusCode::NOT_FOUND, Body::empty()),
            }
        }
    })
}

// ---- Helpers.

const LIMIT: Duration = Duration::from_secs(20);

fn uri(server: &Server, path: &str) -> Uri {
    format!("http://{}{path}", server.local_addr())
        .parse()
        .unwrap()
}

fn get(uri: Uri) -> Request<Body> {
    Request::builder().uri(uri).body(Body::empty()).unwrap()
}

fn post(uri: Uri, body: Body) -> Request<Body> {
    Request::builder()
        .method(Method::POST)
        .uri(uri)
        .body(body)
        .unwrap()
}

async fn text(response: Response<Body>) -> String {
    String::from_utf8(
        response
            .into_body()
            .collect(usize::MAX)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap()
}

async fn send(client: &dyn HttpClient, request: Request<Body>) -> Response<Body> {
    client
        .send(request, SendOptions::default())
        .await
        .expect("request succeeds")
}

async fn wait_until(runtime: &RuntimeHandle, what: &str, condition: impl Fn() -> bool) {
    for _ in 0..400 {
        if condition() {
            return;
        }
        runtime
            .sleep_until(runtime.now() + Duration::from_millis(10))
            .await;
    }
    panic!("timed out waiting for {what}");
}

async fn raw_write(io: &mut Box<dyn RawIo>, data: &[u8]) -> io::Result<()> {
    let mut written = 0;
    while written < data.len() {
        written += poll_fn(|cx| Pin::new(&mut **io).poll_write(cx, &data[written..])).await?;
    }
    poll_fn(|cx| Pin::new(&mut **io).poll_flush(cx)).await
}

async fn raw_read(io: &mut Box<dyn RawIo>, buffer: &mut [u8]) -> io::Result<usize> {
    poll_fn(|cx| Pin::new(&mut **io).poll_read(cx, buffer)).await
}

async fn raw_status_line(io: &mut Box<dyn RawIo>) -> String {
    let mut seen = Vec::new();
    let mut buffer = [0u8; 512];
    while !seen.windows(2).any(|pair| pair == b"\r\n") {
        let read = raw_read(io, &mut buffer).await.expect("the server answers");
        assert!(read > 0, "the connection closed before a status line");
        seen.extend_from_slice(&buffer[..read]);
    }
    let end = seen.windows(2).position(|pair| pair == b"\r\n").unwrap();
    String::from_utf8_lossy(&seen[..end]).into_owned()
}

/// The status line the server answers a request with, or `None` when the connection is closed or reset first.
async fn status_if_served(io: &mut Box<dyn RawIo>) -> Option<String> {
    raw_write(io, b"GET /hello HTTP/1.1\r\nHost: t\r\n\r\n")
        .await
        .ok()?;
    let mut seen = Vec::new();
    let mut buffer = [0u8; 512];
    while !seen.windows(2).any(|pair| pair == b"\r\n") {
        match raw_read(io, &mut buffer).await {
            Ok(0) | Err(_) => return None,
            Ok(read) => seen.extend_from_slice(&buffer[..read]),
        }
    }
    let end = seen.windows(2).position(|pair| pair == b"\r\n")?;
    Some(String::from_utf8_lossy(&seen[..end]).into_owned())
}

fn config() -> Config {
    Config::default()
}

async fn serve(transport: &dyn Transport, state: &Arc<State>, config: Config) -> Server {
    transport
        .serve(handler(Arc::clone(state), config.limits), config)
        .await
        .expect("the server starts")
}

// ---- Checks.

/// Requests and responses carry methods, paths, statuses, headers and bodies both ways, and unknown paths are 404.
pub async fn request_and_response(transport: &dyn Transport) {
    let state = Arc::default();
    let server = serve(transport, &state, config()).await;
    let client = transport.client(ClientConfig::default());

    let response = send(&*client, get(uri(&server, "/hello"))).await;
    assert_eq!(
        (response.status(), text(response).await),
        (StatusCode::OK, "hello".into())
    );

    let response = send(&*client, post(uri(&server, "/echo"), Body::from("ping"))).await;
    assert_eq!(text(response).await, "ping");

    let response = send(&*client, get(uri(&server, "/status"))).await;
    assert_eq!(response.status(), StatusCode::IM_A_TEAPOT);
    assert_eq!(response.headers()["x-test"], "yes");

    let response = send(&*client, get(uri(&server, "/nope"))).await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    server.shutdown(Duration::from_secs(1)).await;
}

/// A body far larger than the channel in front of it passes through intact, in both directions, at once.
pub async fn streaming_echo_larger_than_the_channel(transport: &dyn Transport) {
    let state = Arc::default();
    let server = serve(transport, &state, config()).await;
    let client = transport.client(ClientConfig::default());
    let runtime = transport.runtime();
    let (sender, body) = Body::channel(2, 64 * 1024);
    const CHUNKS: usize = 64;
    runtime.spawn(async move {
        for index in 0..CHUNKS {
            let _ = sender.send(Bytes::from(vec![index as u8; 64 * 1024])).await;
        }
    });
    let response = send(&*client, post(uri(&server, "/echo"), body)).await;
    let echoed = response.into_body().collect(usize::MAX).await.unwrap();
    assert_eq!(echoed.len(), CHUNKS * 64 * 1024);
    for (index, chunk) in echoed.chunks(64 * 1024).enumerate() {
        assert!(
            chunk.iter().all(|byte| *byte == index as u8),
            "chunk {index} was altered"
        );
    }
    server.shutdown(Duration::from_secs(1)).await;
}

/// A task spawned on the request scope keeps feeding a streaming body after the handler has returned, and the body
/// reaches the client in pieces as they are produced.
pub async fn stream_producer_outlives_the_handler(transport: &dyn Transport) {
    let state = Arc::default();
    let server = serve(transport, &state, config()).await;
    let client = transport.client(ClientConfig::default());
    let runtime = transport.runtime();
    let response = send(&*client, get(uri(&server, "/stream"))).await;
    let mut body = response.into_body();
    let mut arrivals = Vec::new();
    let mut total = 0;
    while let Some(frame) = poll_fn(|cx| Pin::new(&mut body).poll_frame(cx)).await {
        if let Ok(data) = frame.expect("frame").into_data() {
            total += data.len();
            arrivals.push(runtime.now());
        }
    }
    assert_eq!(total, 5 * 1024);
    assert!(
        arrivals.last().unwrap().duration_since(arrivals[0]) >= Duration::from_millis(40),
        "the body arrived all at once"
    );
    server.shutdown(Duration::from_secs(1)).await;
}

/// A client that stops reading stops the producer: it cannot run ahead by more than the buffers hold. Reading again
/// lets it continue, and closing the connection ends it.
pub async fn back_pressure_reaches_the_producer(transport: &dyn Transport) {
    let state: Arc<State> = Arc::default();
    let server = serve(transport, &state, config()).await;
    let runtime = transport.runtime();
    let mut io = transport
        .connect(server.local_addr())
        .await
        .expect("connects");
    raw_write(&mut io, b"GET /big/512 HTTP/1.1\r\nHost: t\r\n\r\n")
        .await
        .unwrap();
    runtime
        .sleep_until(runtime.now() + Duration::from_millis(500))
        .await;
    let first = state.sent_bytes.load(Ordering::SeqCst);
    runtime
        .sleep_until(runtime.now() + Duration::from_millis(300))
        .await;
    let second = state.sent_bytes.load(Ordering::SeqCst);
    assert!(
        first < 128 * 1024 * 1024,
        "the producer ran ahead: {first} bytes with nobody reading"
    );
    assert_eq!(first, second, "the producer kept going with nobody reading");

    let mut buffer = vec![0u8; 256 * 1024];
    let mut read = 0;
    while read < 16 * 1024 * 1024 {
        let count = raw_read(&mut io, &mut buffer).await.unwrap();
        assert!(count > 0);
        read += count;
    }
    assert!(
        state.sent_bytes.load(Ordering::SeqCst) > second,
        "reading did not release the producer"
    );
    drop(io);
    wait_until(
        &runtime,
        "the producer to stop after the disconnect",
        || state.producer_done.load(Ordering::SeqCst),
    )
    .await;
    server.shutdown(Duration::from_secs(1)).await;
}

/// A client that goes away while the handler waits cancels the request scope: the tasks on it and the handler's own
/// future are dropped.
pub async fn disconnect_cancels_the_request(transport: &dyn Transport) {
    let state: Arc<State> = Arc::default();
    let server = serve(transport, &state, config()).await;
    let runtime = transport.runtime();
    let mut io = transport
        .connect(server.local_addr())
        .await
        .expect("connects");
    raw_write(&mut io, b"GET /watch HTTP/1.1\r\nHost: t\r\n\r\n")
        .await
        .unwrap();
    wait_until(&runtime, "the handler to start", || {
        state.started.load(Ordering::SeqCst) == 1
    })
    .await;
    assert_eq!(state.dropped.load(Ordering::SeqCst), 0);
    drop(io);
    wait_until(&runtime, "the request to be cancelled", || {
        state.dropped.load(Ordering::SeqCst) == 2
    })
    .await;
    server.shutdown(Duration::from_secs(1)).await;
}

/// A handler that does not produce a response head in time is dropped and the client gets 503.
pub async fn deadline_answers_503(transport: &dyn Transport) {
    let state: Arc<State> = Arc::default();
    let config = Config {
        request_timeout: Some(Duration::from_millis(150)),
        ..config()
    };
    let server = serve(transport, &state, config).await;
    let client = transport.client(ClientConfig::default());
    let response = send(&*client, get(uri(&server, "/pending"))).await;
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(
        state.dropped.load(Ordering::SeqCst),
        1,
        "the handler was not dropped"
    );
    server.shutdown(Duration::from_secs(1)).await;
}

/// Bodies and heads over the limits are refused, and at the limit are not.
pub async fn body_and_header_limits(transport: &dyn Transport) {
    let state: Arc<State> = Arc::default();
    let limits = Limits {
        max_body_bytes: 1024,
        max_header_bytes: 8192,
        ..Limits::default()
    };
    let server = serve(transport, &state, Config { limits, ..config() }).await;
    let client = transport.client(ClientConfig::default());

    let at_limit = send(
        &*client,
        post(uri(&server, "/collect"), Body::from(vec![0u8; 1024])),
    )
    .await;
    assert_eq!(
        (at_limit.status(), text(at_limit).await),
        (StatusCode::OK, "1024".into())
    );

    let declared = send(
        &*client,
        post(uri(&server, "/collect"), Body::from(vec![0u8; 1025])),
    )
    .await;
    assert_eq!(declared.status(), StatusCode::PAYLOAD_TOO_LARGE);

    // No declared length: the cut happens as the body is read.
    let (sender, body) = Body::channel(2, 512);
    transport.runtime().spawn(async move {
        for _ in 0..8 {
            let _ = sender.send(Bytes::from(vec![0u8; 512])).await;
        }
    });
    let streamed = send(&*client, post(uri(&server, "/collect"), body)).await;
    assert_eq!(streamed.status(), StatusCode::PAYLOAD_TOO_LARGE);

    let mut io = transport
        .connect(server.local_addr())
        .await
        .expect("connects");
    let head = format!(
        "GET /hello HTTP/1.1\r\nHost: t\r\nX-Big: {}\r\n\r\n",
        "a".repeat(16 * 1024)
    );
    raw_write(&mut io, head.as_bytes()).await.unwrap();
    assert!(
        raw_status_line(&mut io).await.contains("431"),
        "an oversize head must be answered with 431"
    );
    server.shutdown(Duration::from_secs(1)).await;
}

/// Shutdown lets a request in flight finish, refuses new connections, and returns once the work is done.
pub async fn graceful_shutdown_completes_requests_in_flight(transport: &dyn Transport) {
    let state: Arc<State> = Arc::default();
    let server = serve(transport, &state, config()).await;
    let addr = server.local_addr();
    let client = transport.client(ClientConfig::default());
    let runtime = transport.runtime();
    let request = send_owned(&client, get(uri(&server, "/sleep/300")), &runtime);
    wait_until(&runtime, "the handler to start", || {
        state.started.load(Ordering::SeqCst) == 1
    })
    .await;
    let began = runtime.now();
    server.shutdown(Duration::from_secs(10)).await;
    let took = runtime.now().duration_since(began);
    assert!(
        took < Duration::from_secs(5),
        "shutdown waited out its grace period: {took:?}"
    );
    let response = request
        .await
        .expect("the task ran")
        .expect("the request in flight finished");
    assert_eq!(
        (response.status(), text(response).await),
        (StatusCode::OK, "slept".into())
    );
    assert!(
        transport.connect(addr).await.is_err(),
        "a new connection was accepted after shutdown"
    );
}

fn send_owned(
    client: &Arc<dyn HttpClient>,
    request: Request<Body>,
    runtime: &RuntimeHandle,
) -> turul_rt::JoinHandle<Result<Response<Body>, HttpError>> {
    let client = Arc::clone(client);
    runtime.spawn(async move { client.send(request, SendOptions::default()).await })
}

/// When the grace period runs out, what is still running is cancelled and its futures dropped.
pub async fn shutdown_grace_expiry_cancels_what_is_left(transport: &dyn Transport) {
    let state: Arc<State> = Arc::default();
    let server = serve(transport, &state, config()).await;
    let client = transport.client(ClientConfig::default());
    let runtime = transport.runtime();
    let request = send_owned(&client, get(uri(&server, "/pending")), &runtime);
    wait_until(&runtime, "the handler to start", || {
        state.started.load(Ordering::SeqCst) == 1
    })
    .await;
    server.shutdown(Duration::from_millis(100)).await;
    wait_until(&runtime, "the handler to be dropped", || {
        state.dropped.load(Ordering::SeqCst) == 1
    })
    .await;
    assert!(
        request.await.expect("the task ran").is_err(),
        "a request cancelled by shutdown must fail"
    );
}

/// Once shutdown has returned the listener is closed: a new connection is refused, with no request in flight to have
/// kept the server waiting.
pub async fn shutdown_closes_the_listener(transport: &dyn Transport) {
    let state: Arc<State> = Arc::default();
    let server = serve(transport, &state, config()).await;
    let addr = server.local_addr();
    server.shutdown(Duration::from_secs(1)).await;
    // A blocking connect: the runtime gets no chance to close the listener between the return and the attempt.
    assert!(
        std::net::TcpStream::connect_timeout(&addr, Duration::from_secs(1)).is_err(),
        "the listener was still open after shutdown returned"
    );
}

/// A stream that watches the shutdown signal ends cleanly at once, so shutdown does not wait out its grace period.
pub async fn shutdown_ends_watching_streams(transport: &dyn Transport) {
    let state: Arc<State> = Arc::default();
    let server = serve(transport, &state, config()).await;
    let client = transport.client(ClientConfig::default());
    let runtime = transport.runtime();
    let response = send(&*client, get(uri(&server, "/idle-stream"))).await;
    let reader = runtime.spawn(async move { response.into_body().collect(usize::MAX).await });
    let began = runtime.now();
    server.shutdown(Duration::from_secs(10)).await;
    assert!(
        runtime.now().duration_since(began) < Duration::from_secs(5),
        "shutdown waited for an idle stream"
    );
    let body = reader
        .await
        .expect("the reader ran")
        .expect("the stream ended cleanly");
    assert!(body.is_empty());
}

/// Many clients and many connections at once all get their own answers.
pub async fn many_concurrent_connections(transport: &dyn Transport) {
    let state: Arc<State> = Arc::default();
    let server = serve(transport, &state, config()).await;
    let runtime = transport.runtime();
    let addr = server.local_addr();
    let mut tasks = Vec::new();
    for worker in 0..48u32 {
        let client = transport.client(ClientConfig::default());
        tasks.push(runtime.spawn(async move {
            for round in 0..10u32 {
                let payload = format!("{worker}-{round}");
                let uri: Uri = format!("http://{addr}/echo").parse().unwrap();
                let response = send(&*client, post(uri, Body::from(payload.clone()))).await;
                assert_eq!(text(response).await, payload);
            }
        }));
    }
    for task in tasks {
        task.await.expect("a client finished");
    }
    server.shutdown(Duration::from_secs(2)).await;
}

/// A client reuses its connection while it stays open, and opens another when the server closes it.
pub async fn pool_reuses_connections(transport: &dyn Transport) {
    let state: Arc<State> = Arc::default();
    let server = serve(transport, &state, config()).await;
    let client = transport.client(ClientConfig::default());
    let mut ports = Vec::new();
    for _ in 0..6 {
        let response = send(&*client, get(uri(&server, "/peer"))).await;
        ports.push(text(response).await);
    }
    assert!(
        ports.iter().all(|port| *port == ports[0]),
        "the connection was not reused: {ports:?}"
    );

    let closing = Request::builder()
        .uri(uri(&server, "/peer"))
        .header("connection", "close")
        .body(Body::empty())
        .unwrap();
    let last = text(send(&*client, closing).await).await;
    assert_eq!(
        last, ports[0],
        "the closing request itself still used the pooled connection"
    );
    let after = text(send(&*client, get(uri(&server, "/peer"))).await).await;
    assert_ne!(after, ports[0], "a closed connection was reused");
    server.shutdown(Duration::from_secs(1)).await;
}

/// A deadline and a cancelled token each end a request the server never answers, and the server notices.
pub async fn client_deadline_and_cancel(transport: &dyn Transport) {
    let state: Arc<State> = Arc::default();
    let server = serve(transport, &state, config()).await;
    let client = transport.client(ClientConfig::default());
    let runtime = transport.runtime();

    let options = SendOptions {
        deadline: Some(runtime.now() + Duration::from_millis(100)),
        cancel: None,
    };
    let timed_out = client.send(get(uri(&server, "/pending")), options).await;
    assert!(
        matches!(timed_out, Err(HttpError::Timeout)),
        "expected a timeout"
    );

    let token = CancellationToken::new();
    let stopper = token.clone();
    let stop_runtime = runtime.clone();
    let seen = Arc::clone(&state);
    runtime.spawn(async move {
        // The first request above started one handler; the second is the one in flight.
        wait_until(&stop_runtime, "the second handler to start", || {
            seen.started.load(Ordering::SeqCst) == 2
        })
        .await;
        stopper.cancel();
    });
    let options = SendOptions {
        deadline: None,
        cancel: Some(token),
    };
    let cancelled = client.send(get(uri(&server, "/pending")), options).await;
    assert!(
        matches!(cancelled, Err(HttpError::Cancelled)),
        "expected a cancellation"
    );

    wait_until(&runtime, "the server to see both clients leave", || {
        state.dropped.load(Ordering::SeqCst) == 2
    })
    .await;
    let response = send(&*client, get(uri(&server, "/hello"))).await;
    assert_eq!(response.status(), StatusCode::OK);
    server.shutdown(Duration::from_secs(1)).await;
}

/// Hundreds of clients that connect and vanish before the server can dispatch anything (before any byte, or
/// mid-head) start no handler and leave nothing behind. Shutdown is the synchronisation point of these storms: it returns only once every
/// connection is gone, so the counts are final when it does.
pub async fn disconnect_before_dispatch(transport: &dyn Transport) {
    let state = disconnect_storm(transport, &[0, 1]).await;
    assert_eq!(
        state.started.load(Ordering::SeqCst),
        0,
        "a handler started for a request whose head never arrived"
    );
}

/// A complete request and its close arriving together: the server cannot tell it from a half-close, so the handler
/// may or may not start. Either way nothing is left behind.
pub async fn request_and_close_arrive_together(transport: &dyn Transport) {
    disconnect_storm(transport, &[3]).await;
}

/// 300 clients, each in one of `stages`: 0 connects and sends nothing, 1 sends part of a head, 3 sends a complete
/// request. Each then drops its connection at once. Returns the state after shutdown, when every connection is gone.
async fn disconnect_storm(transport: &dyn Transport, stages: &[usize]) -> Arc<State> {
    // In waves of 50, so the listen backlog is never what the check measures.
    const CLIENTS: usize = 300;
    let state: Arc<State> = Arc::default();
    let server = serve(transport, &state, config()).await;
    let runtime = transport.runtime();
    let addr = server.local_addr();
    for wave in 0..CLIENTS / 50 {
        let mut tasks = Vec::new();
        for index in (wave * 50)..(wave * 50 + 50) {
            let (connect, stage) = (transport.connect(addr), stages[index % stages.len()]);
            tasks.push(runtime.spawn(async move {
                let mut io = connect.await.expect("connects");
                let bytes: &[u8] = match stage {
                    0 => b"",
                    1 => b"GET /pending HTT",
                    _ => b"GET /pending HTTP/1.1\r\nHost: t\r\n\r\n",
                };
                if !bytes.is_empty() {
                    raw_write(&mut io, bytes).await.expect("writes");
                }
                drop(io);
            }));
        }
        for task in tasks {
            task.await.expect("a client finished");
        }
    }
    let began = runtime.now();
    server.shutdown(Duration::from_secs(10)).await;
    assert!(
        runtime.now().duration_since(began) < Duration::from_secs(5),
        "shutdown waited for connections that their clients had already closed"
    );
    assert_eq!(
        state.started.load(Ordering::SeqCst),
        state.dropped.load(Ordering::SeqCst),
        "every handler that started must be dropped"
    );
    state
}

/// Clients that leave while their handlers are running cancel exactly those handlers. The clients hold their
/// connections until every handler of the wave has started, so the disconnect always lands during execution.
pub async fn disconnect_during_handler(transport: &dyn Transport) {
    const WAVES: usize = 4;
    const PER_WAVE: usize = 50;
    let state: Arc<State> = Arc::default();
    let server = serve(transport, &state, config()).await;
    let runtime = transport.runtime();
    let addr = server.local_addr();
    for wave in 1..=WAVES {
        let release = turul_rt::CancellationToken::new();
        let mut tasks = Vec::new();
        for _ in 0..PER_WAVE {
            let (connect, release) = (transport.connect(addr), release.clone());
            tasks.push(runtime.spawn(async move {
                let mut io = connect.await.expect("connects");
                raw_write(&mut io, b"GET /pending HTTP/1.1\r\nHost: t\r\n\r\n")
                    .await
                    .expect("writes");
                release.cancelled().await;
                drop(io);
            }));
        }
        let target = wave * PER_WAVE;
        wait_until(&runtime, "every handler of the wave to start", || {
            state.started.load(Ordering::SeqCst) == target
        })
        .await;
        assert_eq!(
            state.dropped.load(Ordering::SeqCst),
            target - PER_WAVE,
            "a handler was dropped while its client was still connected"
        );
        release.cancel();
        for task in tasks {
            task.await.expect("a client finished");
        }
        wait_until(&runtime, "every handler of the wave to be dropped", || {
            state.dropped.load(Ordering::SeqCst) == target
        })
        .await;
    }
    let client = transport.client(ClientConfig::default());
    assert_eq!(
        send(&*client, get(uri(&server, "/hello"))).await.status(),
        StatusCode::OK
    );
    server.shutdown(Duration::from_secs(2)).await;
}

/// A client that leaves part-way through a request body: the handler is already running, waiting for the rest of
/// the body, and must never see the truncated body as a complete one. It ends (the handler's future is dropped, or its
/// body read fails) and nothing is left behind.
pub async fn disconnect_during_request_body(transport: &dyn Transport) {
    let state: Arc<State> = Arc::default();
    let server = serve(transport, &state, config()).await;
    let runtime = transport.runtime();
    let mut io = transport
        .connect(server.local_addr())
        .await
        .expect("connects");
    raw_write(
        &mut io,
        b"POST /upload HTTP/1.1\r\nHost: t\r\nContent-Length: 100\r\n\r\nabc",
    )
    .await
    .unwrap();
    wait_until(&runtime, "the handler to start", || {
        state.started.load(Ordering::SeqCst) == 1
    })
    .await;
    assert_eq!(
        state.dropped.load(Ordering::SeqCst),
        0,
        "the handler ended while the client was still sending"
    );
    drop(io);
    wait_until(&runtime, "the handler to end after the client left", || {
        state.dropped.load(Ordering::SeqCst) == 1
    })
    .await;
    assert!(
        !state.upload_complete.load(Ordering::SeqCst),
        "the handler read a truncated body as a complete one"
    );
    server.shutdown(Duration::from_secs(1)).await;
}

/// A client that leaves part-way through a response stream ends the producer on the request scope before it has
/// produced the whole stream.
pub async fn disconnect_during_response_stream(transport: &dyn Transport) {
    let state: Arc<State> = Arc::default();
    let server = serve(transport, &state, config()).await;
    let runtime = transport.runtime();
    let mut io = transport
        .connect(server.local_addr())
        .await
        .expect("connects");
    raw_write(&mut io, b"GET /big/512 HTTP/1.1\r\nHost: t\r\n\r\n")
        .await
        .unwrap();
    let mut buffer = vec![0u8; 64 * 1024];
    let mut read = 0;
    while read < 1024 * 1024 {
        let count = raw_read(&mut io, &mut buffer)
            .await
            .expect("the stream delivers");
        assert!(count > 0, "the stream ended before the client left");
        read += count;
    }
    assert!(
        !state.producer_done.load(Ordering::SeqCst),
        "the producer ended while its client was still reading"
    );
    drop(io);
    wait_until(
        &runtime,
        "the producer to end after the client left",
        || state.producer_done.load(Ordering::SeqCst),
    )
    .await;
    // The producer's future has dropped, so it can send nothing more; what it sent is what the client's departure left.
    let stopped_at = state.sent_bytes.load(Ordering::SeqCst);
    assert!(
        stopped_at < 512 * 1024 * 1024,
        "the whole stream was produced"
    );
    server.shutdown(Duration::from_secs(1)).await;
}

/// The transport cancels what belongs to the request and nothing else: work that the handler hands to the runtime
/// outside the request scope keeps running after the client has gone, so durable execution is never cancelled by a
/// disconnect.
pub async fn disconnect_leaves_work_outside_the_request_running(transport: &dyn Transport) {
    let state: Arc<State> = Arc::default();
    let server = serve(transport, &state, config()).await;
    let runtime = transport.runtime();
    let mut io = transport
        .connect(server.local_addr())
        .await
        .expect("connects");
    raw_write(&mut io, b"GET /durable HTTP/1.1\r\nHost: t\r\n\r\n")
        .await
        .unwrap();
    wait_until(&runtime, "the handler to start", || {
        state.started.load(Ordering::SeqCst) == 1
    })
    .await;
    drop(io);
    // The handler and the task on the request scope are both dropped.
    wait_until(&runtime, "the request to be cancelled", || {
        state.dropped.load(Ordering::SeqCst) == 2
    })
    .await;
    // It is still running after the client has gone: its tick count keeps advancing.
    let ticks = state.durable_ticks.load(Ordering::SeqCst);
    wait_until(
        &runtime,
        "the work outside the request to keep running",
        || state.durable_ticks.load(Ordering::SeqCst) > ticks,
    )
    .await;
    assert!(
        !state.durable_done.load(Ordering::SeqCst),
        "the work outside the request finished before it was released"
    );
    state.durable_release.store(true, Ordering::SeqCst);
    wait_until(
        &runtime,
        "the work outside the request to finish after the disconnect",
        || state.durable_done.load(Ordering::SeqCst),
    )
    .await;
    server.shutdown(Duration::from_secs(1)).await;
}

/// Runs `check` with a limit, so a stuck check fails and does not hang the run.
pub async fn within<F: Future>(transport: &dyn Transport, check: F) -> F::Output {
    transport
        .runtime()
        .timeout(LIMIT, check)
        .await
        .expect("the check finished within its limit")
}

macro_rules! socket_transport {
    ($feature:literal, $name:ident, $sockets:ident, $connector:ident, $backend:literal) => {
        #[doc = concat!("The ", $backend, " backend's sockets as a [`Transport`].")]
        #[cfg(feature = $feature)]
        pub struct $name {
            runtime: RuntimeHandle,
        }

        #[cfg(feature = $feature)]
        impl $name {
            pub fn new(runtime: RuntimeHandle) -> Self {
                Self { runtime }
            }
        }

        #[cfg(feature = $feature)]
        impl Transport for $name {
            fn runtime(&self) -> RuntimeHandle {
                self.runtime.clone()
            }

            fn serve(
                &self,
                handler: Arc<dyn Handler>,
                config: Config,
            ) -> BoxFuture<'_, io::Result<Server>> {
                Box::pin(async move {
                    let listener =
                        $sockets::net::TcpListener::bind(([127, 0, 0, 1], 0).into()).await?;
                    Server::bind(listener, handler, config, &self.runtime)
                })
            }

            fn client(&self, config: ClientConfig) -> Arc<dyn HttpClient> {
                Arc::new(crate::hyper::Client::new(
                    crate::$connector,
                    &self.runtime,
                    config,
                ))
            }

            fn connect(&self, addr: SocketAddr) -> BoxFuture<'static, io::Result<Box<dyn RawIo>>> {
                Box::pin(async move {
                    let stream =
                        $sockets::net::TcpStream::connect(&addr.ip().to_string(), addr.port())
                            .await?;
                    Ok(Box::new(stream) as Box<dyn RawIo>)
                })
            }
        }
    };
}

socket_transport!(
    "rt-tokio",
    TokioTransport,
    turul_rt_tokio,
    TokioConnector,
    "tokio"
);
socket_transport!(
    "rt-native",
    NativeTransport,
    turul_rt_native,
    NativeConnector,
    "native"
);

/// A handler that panics is answered with 500 while its response head is unsent, whether it panics when called, on
/// its first poll or after it has yielded. What it owned is dropped, the request's scope is cancelled, and the server
/// goes on serving.
pub async fn handler_panic_answers_500_and_the_server_keeps_serving(transport: &dyn Transport) {
    let state: Arc<State> = Arc::default();
    let server = transport
        .serve(
            Arc::new(PanicsOnCall(handler(Arc::clone(&state), config().limits))),
            config(),
        )
        .await
        .expect("the server starts");
    let client = transport.client(ClientConfig::default());
    let runtime = transport.runtime();
    for path in ["/panic-call", "/panic", "/panic-late"] {
        let response = send(&*client, get(uri(&server, path))).await;
        assert_eq!(
            response.status(),
            StatusCode::INTERNAL_SERVER_ERROR,
            "{path}"
        );
    }
    // The yielding handler's own state and the task it put on the request scope are both dropped.
    wait_until(
        &runtime,
        "a panicked request to release what it owned",
        || state.dropped.load(Ordering::SeqCst) == 2,
    )
    .await;
    assert_eq!(state.started.load(Ordering::SeqCst), 1);
    let response = send(&*client, get(uri(&server, "/hello"))).await;
    assert_eq!(
        (response.status(), text(response).await),
        (StatusCode::OK, "hello".into())
    );
    server.shutdown(Duration::from_secs(1)).await;
}

/// A panic after the response head is sent cannot be answered with 500: the head stays 200 and the body does not end
/// cleanly, so the client can tell it is incomplete. Only that connection is affected: another client's connection
/// goes on, and the server accepts new ones. A producer task that panics after the head is isolated the same way, and
/// its body ends with an error too: a stream that failed is never read as one that finished.
pub async fn panic_after_the_head_is_sent_ends_only_that_connection(transport: &dyn Transport) {
    let state: Arc<State> = Arc::default();
    let server = serve(transport, &state, config()).await;
    let bystander = transport.client(ClientConfig::default());
    let before = text(send(&*bystander, get(uri(&server, "/peer"))).await).await;

    let client = transport.client(ClientConfig::default());
    let response = send(&*client, get(uri(&server, "/panic-body"))).await;
    assert_eq!(
        response.status(),
        StatusCode::OK,
        "the head was already sent"
    );
    assert!(
        response.into_body().collect(usize::MAX).await.is_err(),
        "a body that panicked ended as if it were complete"
    );

    let response = send(&*client, get(uri(&server, "/panic-producer"))).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert!(
        response.into_body().collect(usize::MAX).await.is_err(),
        "a producer that panicked ended its body as if it were complete"
    );

    let after = text(send(&*bystander, get(uri(&server, "/peer"))).await).await;
    assert_eq!(before, after, "another client's connection was disturbed");
    let fresh = transport.client(ClientConfig::default());
    let response = send(&*fresh, get(uri(&server, "/hello"))).await;
    assert_eq!(
        (response.status(), text(response).await),
        (StatusCode::OK, "hello".into())
    );
    server.shutdown(Duration::from_secs(1)).await;
}

/// A handler is given a child of the server's shutdown token. Cancelling what it was given stops nothing else: the
/// connection it ran on and new connections are served, and the server's own shutdown still reaches the handlers
/// (`shutdown_ends_watching_streams`).
pub async fn a_handler_cannot_cancel_the_servers_shutdown(transport: &dyn Transport) {
    let state: Arc<State> = Arc::default();
    let server = serve(transport, &state, config()).await;
    let client = transport.client(ClientConfig::default());
    let before = text(send(&*client, get(uri(&server, "/peer"))).await).await;
    let response = send(&*client, get(uri(&server, "/cancel-shutdown"))).await;
    assert_eq!(text(response).await, "cancelled");

    let after = text(send(&*client, get(uri(&server, "/peer"))).await).await;
    assert_eq!(
        before, after,
        "the connection the handler ran on did not survive"
    );
    let new_connection = transport.client(ClientConfig::default());
    let response = send(&*new_connection, get(uri(&server, "/hello"))).await;
    assert_eq!(text(response).await, "hello");
    server.shutdown(Duration::from_secs(1)).await;
}

/// At `max_connections` a further connection is closed at once, the connections being served are untouched, rejected
/// connections take nothing from the count, and when a served connection closes the freed place is taken again.
pub async fn connection_cap_rejects_the_excess_and_recovers(transport: &dyn Transport) {
    let state: Arc<State> = Arc::default();
    let config = Config {
        max_connections: Some(2),
        ..config()
    };
    let server = serve(transport, &state, config).await;
    let runtime = transport.runtime();
    let addr = server.local_addr();
    let ok = Some("HTTP/1.1 200 OK".to_owned());

    let mut first = transport.connect(addr).await.expect("connects");
    let mut second = transport.connect(addr).await.expect("connects");
    assert_eq!(status_if_served(&mut first).await, ok);
    assert_eq!(status_if_served(&mut second).await, ok);

    for attempt in 0..3 {
        let mut excess = transport.connect(addr).await.expect("the kernel accepts");
        assert_eq!(
            status_if_served(&mut excess).await,
            None,
            "connection {attempt} over the cap was served"
        );
    }
    assert_eq!(
        status_if_served(&mut first).await,
        ok,
        "a connection being served was disturbed"
    );

    drop(second);
    let mut replacement = None;
    for _ in 0..400 {
        let mut candidate = transport.connect(addr).await.expect("connects");
        if status_if_served(&mut candidate).await == ok {
            replacement = Some(candidate);
            break;
        }
        runtime
            .sleep_until(runtime.now() + Duration::from_millis(10))
            .await;
    }
    let mut replacement = replacement.expect("the freed place was never taken");

    let mut excess = transport.connect(addr).await.expect("the kernel accepts");
    assert_eq!(
        status_if_served(&mut excess).await,
        None,
        "more connections than the cap were served after recovery"
    );
    assert_eq!(status_if_served(&mut first).await, ok);
    assert_eq!(status_if_served(&mut replacement).await, ok);
    server.shutdown(Duration::from_secs(1)).await;
}

/// The cap's edges: one serves exactly one connection, zero serves none, and `None` serves every connection at once.
pub async fn connection_cap_boundaries(transport: &dyn Transport) {
    let state: Arc<State> = Arc::default();
    let ok = Some("HTTP/1.1 200 OK".to_owned());
    for (cap, served) in [(Some(1), 1), (Some(0), 0), (None, 8)] {
        let config = Config {
            max_connections: cap,
            ..config()
        };
        let server = serve(transport, &state, config).await;
        let mut held = Vec::new();
        for index in 0..8 {
            let mut io = transport
                .connect(server.local_addr())
                .await
                .expect("connects");
            let status = status_if_served(&mut io).await;
            assert_eq!(
                status == ok,
                index < served,
                "cap {cap:?}: connection {index} got {status:?}"
            );
            held.push(io);
        }
        server.shutdown(Duration::from_secs(1)).await;
    }
}

/// A server whose accept loop ended with a fatal error reports it once through `failed`, and `shutdown` after that
/// returns: the accept loop's result is read once.
pub async fn shutdown_after_a_failed_accept_returns(transport: &dyn Transport) {
    let runtime = transport.runtime();
    let handler = |_: Request<Body>, _: RequestContext| async { respond(StatusCode::OK, "unused") };
    let mut server =
        Server::bind(FailingListener, handler, config(), &runtime).expect("the server starts");
    let error = server.failed().await;
    assert_eq!(error.to_string(), "accept failed on purpose");
    server.shutdown(Duration::from_secs(1)).await;
}

/// A response that carries `Connection: close` is read to its end before the client lets the connection go, and the
/// connection is not pooled.
pub async fn client_reads_the_whole_body_of_a_closing_response(transport: &dyn Transport) {
    let state: Arc<State> = Arc::default();
    let server = serve(transport, &state, config()).await;
    let client = transport.client(ClientConfig::default());
    let response = send(&*client, get(uri(&server, "/close-big/4"))).await;
    assert!(
        response
            .headers()
            .get("connection")
            .is_some_and(|value| value == "close")
    );
    let body = response
        .into_body()
        .collect(usize::MAX)
        .await
        .expect("the whole body arrives");
    assert_eq!(body.len(), 4 * 1024 * 1024);
    let next = send(&*client, get(uri(&server, "/hello"))).await;
    assert_eq!(text(next).await, "hello");
    server.shutdown(Duration::from_secs(1)).await;
}
