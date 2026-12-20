//! Soak load against one server for a fixed time: keep-alive requests, a streaming echo, long-lived event streams
//! that readers leave at random, and clients that vanish mid-request. Every response is checked for its status and
//! its content, every stream for its order and its end, and every load task for its own failure. `failures` turns the
//! totals into the reasons a run failed: errors, connect failures, leaked handlers, load that did not run, memory that
//! could not be measured, and memory that kept growing after the warm-up.
//!
//! A `Fault` makes the server answer wrongly on purpose, so the checks themselves are tested: each fault must fail a
//! run (`tests/detects_faults.rs`).

use std::future::poll_fn;
use std::pin::Pin;
use std::process::Command;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

#[cfg(feature = "native")]
use turul_http::NativeConnector as Connector;
#[cfg(not(feature = "native"))]
use turul_http::TokioConnector as Connector;
use turul_http::hyper::{Client, ClientConfig, Config, Server};
use turul_http::{
    Body, BodyError, HttpClient, Request, RequestContext, Response, SendOptions, StatusCode, Uri,
};
use turul_rt::{JoinHandle, RuntimeHandle};
#[cfg(feature = "native")]
use turul_rt_native as backend;
#[cfg(not(feature = "native"))]
use turul_rt_tokio as backend;
use turul_sse::{Decoder, Event, EventStream, Item, StreamConfig};

#[cfg(feature = "native")]
pub const BACKEND: &str = "native";
#[cfg(not(feature = "native"))]
pub const BACKEND: &str = "tokio";

const EVENT_DATA: usize = 200;
/// A run shorter than this is dominated by the allocator settling, so memory growth is not judged.
const GROWTH_JUDGED_FROM: Duration = Duration::from_secs(60);
const GROWTH_LIMIT: f64 = 1.25;

/// How the server answers wrongly, on purpose.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    None,
    /// Every plain request is answered 500.
    WrongStatus,
    /// Every plain request is answered with another body.
    WrongBody,
    /// An echo comes back one byte short.
    ShortEcho,
    /// An event stream ends cleanly after three events.
    StreamEnds,
    /// Event ids skip a number.
    StreamOutOfOrder,
    /// An event stream's body fails after its first event.
    StreamBodyFails,
}

#[derive(Default)]
pub struct Counters {
    requests: AtomicU64,
    echoed_bytes: AtomicU64,
    events_sent: AtomicU64,
    events_read: AtomicU64,
    streams_opened: AtomicU64,
    streams_left: AtomicU64,
    disconnects: AtomicU64,
    errors: AtomicU64,
    connect_errors: AtomicU64,
    live_handlers: AtomicUsize,
    first_errors: Mutex<Vec<String>>,
}

impl Counters {
    /// A failure of the load or of the server's answers. The first few are kept to say what went wrong.
    pub fn note(&self, what: impl Into<String>) {
        self.errors.fetch_add(1, Ordering::Relaxed);
        let mut first = self
            .first_errors
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if first.len() < 5 {
            first.push(what.into());
        }
    }

    /// A failed connect is the host running out of ports or descriptors, and is counted apart from a protocol or
    /// payload failure.
    fn failed(&self, error: &turul_http::HttpError) {
        if matches!(error, turul_http::HttpError::Connect(_)) {
            self.connect_errors.fetch_add(1, Ordering::Relaxed);
        } else {
            self.note(format!("request failed: {error}"));
        }
    }

    pub fn errors(&self) -> u64 {
        self.errors.load(Ordering::Relaxed)
    }

    pub fn connect_errors(&self) -> u64 {
        self.connect_errors.load(Ordering::Relaxed)
    }
}

struct Live(Arc<Counters>);

impl Live {
    fn new(counters: &Arc<Counters>) -> Self {
        counters.live_handlers.fetch_add(1, Ordering::SeqCst);
        Self(Arc::clone(counters))
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        self.0.live_handlers.fetch_sub(1, Ordering::SeqCst);
    }
}

/// The resident memory of this process in KiB, or `None` when it could not be read or came back as zero.
pub fn resident_kib() -> Option<u64> {
    let pid = std::process::id().to_string();
    let out = Command::new("ps")
        .args(["-o", "rss=", "-p", &pid])
        .output()
        .ok()?;
    let kib: u64 = String::from_utf8(out.stdout).ok()?.trim().parse().ok()?;
    (kib > 0).then_some(kib)
}

/// A cheap, repeatable pseudo-random sequence: the soak must not depend on a random-number crate.
fn next(seed: &mut u64) -> u64 {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 7;
    *seed ^= *seed << 17;
    *seed
}

fn event(index: u64, skip: u64) -> Event {
    Event {
        id: Some((index * skip).to_string()),
        data: "x".repeat(EVENT_DATA),
        ..Event::default()
    }
}

async fn serve_request(
    counters: Arc<Counters>,
    fault: Fault,
    request: Request<Body>,
    cx: RequestContext,
) -> Response<Body> {
    let _live = Live::new(&counters);
    match request.uri().path() {
        "/echo" => {
            let mut bytes = request
                .into_body()
                .collect(1 << 20)
                .await
                .unwrap_or_default();
            counters
                .echoed_bytes
                .fetch_add(bytes.len() as u64, Ordering::Relaxed);
            if fault == Fault::ShortEcho {
                bytes = bytes.slice(..bytes.len().saturating_sub(1));
            }
            Response::new(Body::from(bytes))
        }
        "/events" => events(counters, fault, cx),
        "/hold" => std::future::pending().await,
        _ => {
            let mut response = Response::new(Body::from(if fault == Fault::WrongBody {
                "no"
            } else {
                "ok"
            }));
            if fault == Fault::WrongStatus {
                *response.status_mut() = StatusCode::INTERNAL_SERVER_ERROR;
            }
            response
        }
    }
}

fn events(counters: Arc<Counters>, fault: Fault, cx: RequestContext) -> Response<Body> {
    let body = if fault == Fault::StreamBodyFails {
        let (sender, body) = Body::channel(8, 1024);
        cx.spawn(async move {
            let _ = sender
                .send(event(0, 1).encode(1 << 20).expect("an encodable event"))
                .await;
            sender.fail(BodyError::Disconnected);
        });
        body
    } else {
        let (sender, body) = EventStream::channel(
            StreamConfig {
                keep_alive: Duration::from_millis(500),
                ..StreamConfig::default()
            },
            cx.shutdown(),
        );
        let skip = if fault == Fault::StreamOutOfOrder {
            2
        } else {
            1
        };
        cx.spawn(async move {
            let _live = Live::new(&counters);
            let runtime = RuntimeHandle::current();
            let mut index = 0u64;
            loop {
                runtime
                    .sleep_until(runtime.now() + Duration::from_millis(20))
                    .await;
                if sender.send(&event(index, skip)).await.is_err() {
                    return;
                }
                counters.events_sent.fetch_add(1, Ordering::Relaxed);
                index += 1;
                if fault == Fault::StreamEnds && index == 3 {
                    return;
                }
            }
        });
        body
    };
    let mut response = Response::new(body);
    response.headers_mut().insert(
        "content-type",
        "text/event-stream".parse().expect("a header value"),
    );
    response
}

fn uri(addr: std::net::SocketAddr, path: &str) -> Uri {
    format!("http://{addr}{path}").parse().expect("a valid uri")
}

async fn request_loop(
    runtime: RuntimeHandle,
    client: Arc<Client<Connector>>,
    addr: std::net::SocketAddr,
    counters: Arc<Counters>,
    until: turul_rt::Instant,
    mut seed: u64,
) {
    while runtime.now() < until {
        let post = next(&mut seed).is_multiple_of(2);
        let payload = vec![b'p'; (next(&mut seed) % 20_000) as usize];
        let request = if post {
            Request::builder()
                .method("POST")
                .uri(uri(addr, "/echo"))
                .body(Body::from(payload.clone()))
        } else {
            Request::builder().uri(uri(addr, "/")).body(Body::empty())
        }
        .expect("a valid request");
        let expected: &[u8] = if post { &payload } else { b"ok" };
        match client.send(request, SendOptions::default()).await {
            Ok(response) => {
                let status = response.status();
                match response.into_body().collect(1 << 20).await {
                    Ok(body) if status == StatusCode::OK && body[..] == *expected => {
                        counters.requests.fetch_add(1, Ordering::Relaxed);
                    }
                    Ok(body) => counters.note(format!(
                        "wrong answer: status {status}, {} bytes where {} were expected",
                        body.len(),
                        expected.len()
                    )),
                    Err(error) => counters.note(format!("body failed: {error}")),
                }
            }
            Err(error) => counters.failed(&error),
        }
    }
}

async fn stream_loop(
    runtime: RuntimeHandle,
    client: Arc<Client<Connector>>,
    addr: std::net::SocketAddr,
    counters: Arc<Counters>,
    until: turul_rt::Instant,
    mut seed: u64,
) {
    while runtime.now() < until {
        let request = Request::builder()
            .uri(uri(addr, "/events"))
            .body(Body::empty())
            .expect("request");
        let response = match client.send(request, SendOptions::default()).await {
            Ok(response) => response,
            Err(error) => {
                counters.failed(&error);
                continue;
            }
        };
        let is_stream = response
            .headers()
            .get("content-type")
            .is_some_and(|value| value == "text/event-stream");
        if response.status() != StatusCode::OK || !is_stream {
            counters.note(format!(
                "an event stream answered status {} as {:?}",
                response.status(),
                response.headers().get("content-type")
            ));
            continue;
        }
        counters.streams_opened.fetch_add(1, Ordering::Relaxed);
        let mut body = response.into_body();
        let mut decoder = Decoder::new();
        let mut expected_id = 0u64;
        let stay = 100 + next(&mut seed) % 1500;
        let leave = runtime.now() + Duration::from_millis(stay);
        while runtime.now() < leave {
            let frame = runtime
                .timeout(
                    Duration::from_millis(100),
                    poll_fn(|cx| http_body::Body::poll_frame(Pin::new(&mut body), cx)),
                )
                .await;
            match frame {
                Ok(Some(Ok(frame))) => {
                    let Ok(data) = frame.into_data() else {
                        continue;
                    };
                    match decoder.push(data) {
                        Ok(items) => {
                            for item in items {
                                let Item::Event(event) = item else { continue };
                                let in_order = event.id.as_deref()
                                    == Some(expected_id.to_string().as_str())
                                    && event.data.len() == EVENT_DATA;
                                if in_order {
                                    counters.events_read.fetch_add(1, Ordering::Relaxed);
                                } else {
                                    counters.note(format!(
                                        "event {:?} where {expected_id} was expected",
                                        event.id
                                    ));
                                }
                                expected_id += 1;
                            }
                        }
                        Err(error) => counters.note(format!("undecodable stream: {error}")),
                    }
                }
                Ok(Some(Err(error))) => {
                    counters.note(format!("stream body failed: {error}"));
                    break;
                }
                Ok(None) => {
                    counters.note("a stream ended while its reader was still there");
                    break;
                }
                // Nothing arrived within the poll interval.
                Err(_) => {}
            }
        }
        // Dropping the body is the reader leaving.
        drop(body);
        counters.streams_left.fetch_add(1, Ordering::Relaxed);
    }
}

async fn disconnect_loop(
    runtime: RuntimeHandle,
    addr: std::net::SocketAddr,
    counters: Arc<Counters>,
    until: turul_rt::Instant,
    mut seed: u64,
) {
    while runtime.now() < until {
        match backend::net::TcpStream::connect(&addr.ip().to_string(), addr.port()).await {
            Ok(mut stream) => {
                let bytes: &[u8] = match next(&mut seed) % 3 {
                    0 => b"GET /hold HTTP/1.1\r\nHost: s\r\n\r\n",
                    1 => b"POST /echo HTTP/1.1\r\nHost: s\r\nContent-Length: 1000\r\n\r\nabc",
                    _ => b"GET /ho",
                };
                let mut written = 0;
                while written < bytes.len() {
                    match poll_fn(|cx| {
                        futures_io::AsyncWrite::poll_write(
                            Pin::new(&mut stream),
                            cx,
                            &bytes[written..],
                        )
                    })
                    .await
                    {
                        Ok(count) => written += count,
                        Err(_) => break,
                    }
                }
                runtime
                    .sleep_until(runtime.now() + Duration::from_millis(5 + next(&mut seed) % 50))
                    .await;
                drop(stream);
                counters.disconnects.fetch_add(1, Ordering::Relaxed);
            }
            Err(_) => {
                counters.connect_errors.fetch_add(1, Ordering::Relaxed);
            }
        }
        // Every closed connection holds a port in TIME_WAIT for 30 seconds on this host; the pace keeps the churn of
        // both soaks below what the ephemeral range can absorb.
        runtime
            .sleep_until(runtime.now() + Duration::from_millis(100))
            .await;
    }
}

/// Waits for every load task. A task that panicked or was cancelled is a failure of the run, not a smaller load.
pub async fn join_load(tasks: Vec<JoinHandle<()>>, counters: &Counters) {
    for task in tasks {
        if let Err(error) = task.await {
            counters.note(format!("a load task failed: {error}"));
        }
    }
}

/// What a run measured, enough to judge it.
pub struct Totals {
    pub requests: u64,
    pub events_read: u64,
    pub streams_opened: u64,
    pub disconnects: u64,
    pub errors: u64,
    pub connect_errors: u64,
    pub live_handlers: usize,
    pub rss_kib: Vec<u64>,
    pub rss_unreadable: usize,
    pub judge_growth: bool,
    pub first_errors: Vec<String>,
}

impl Totals {
    /// Memory at the end over memory a quarter of the way in, once the allocator has settled.
    pub fn growth(&self) -> Option<f64> {
        let settled = *self.rss_kib.get(self.rss_kib.len() / 4)?;
        Some(*self.rss_kib.last()? as f64 / settled as f64)
    }
}

/// The reasons a run failed; empty when it passed.
pub fn failures(totals: &Totals) -> Vec<String> {
    let mut reasons = Vec::new();
    if totals.errors != 0 {
        reasons.push(format!(
            "{} errors, first: {:?}",
            totals.errors, totals.first_errors
        ));
    }
    if totals.connect_errors != 0 {
        reasons.push(format!("{} connect errors", totals.connect_errors));
    }
    if totals.live_handlers != 0 {
        reasons.push(format!("{} handlers leaked", totals.live_handlers));
    }
    for (name, count) in [
        ("requests", totals.requests),
        ("events read", totals.events_read),
        ("streams opened", totals.streams_opened),
        ("disconnects", totals.disconnects),
    ] {
        if count == 0 {
            reasons.push(format!("no {name}: that load did not run"));
        }
    }
    if totals.rss_unreadable != 0
        || totals.rss_kib.is_empty()
        || (totals.judge_growth && totals.rss_kib.len() < 4)
    {
        reasons.push(format!(
            "memory was not measured: {} readings, {} unreadable",
            totals.rss_kib.len(),
            totals.rss_unreadable
        ));
    } else if totals.judge_growth
        && let Some(growth) = totals.growth()
        && growth > GROWTH_LIMIT
    {
        reasons.push(format!("memory grew {growth:.3}x after the warm-up"));
    }
    reasons
}

/// Runs the soak for `duration`, sampling memory every `sample_every`, and returns its totals. With `print` it writes a
/// line per sample.
pub fn run(duration: Duration, sample_every: Duration, fault: Fault, print: bool) -> Totals {
    let runtime = backend::Runtime::multi_thread(4).expect("a runtime");
    let handle = runtime.handle();
    let counters = Arc::new(Counters::default());
    runtime.block_on(async {
        let listener = backend::net::TcpListener::bind(([127, 0, 0, 1], 0).into())
            .await
            .expect("a listener");
        let shared = Arc::clone(&counters);
        let service = move |request: Request<Body>, cx: RequestContext| {
            serve_request(Arc::clone(&shared), fault, request, cx)
        };
        let server =
            Server::bind(listener, service, Config::default(), &handle).expect("a server");
        let addr = server.local_addr();
        let client = Arc::new(Client::new(Connector, &handle, ClientConfig::default()));
        let until = handle.now() + duration;
        let mut load = Vec::new();
        for index in 0..32u64 {
            load.push(handle.spawn(request_loop(
                handle.clone(),
                Arc::clone(&client),
                addr,
                Arc::clone(&counters),
                until,
                0x9E37_79B9 + index,
            )));
        }
        for index in 0..16u64 {
            load.push(handle.spawn(stream_loop(
                handle.clone(),
                Arc::clone(&client),
                addr,
                Arc::clone(&counters),
                until,
                0xABCD_1234 + index,
            )));
        }
        for index in 0..8u64 {
            load.push(handle.spawn(disconnect_loop(
                handle.clone(),
                addr,
                Arc::clone(&counters),
                until,
                0x1357_9BDF + index,
            )));
        }
        let started = handle.now();
        let mut rss_kib = Vec::new();
        let mut rss_unreadable = 0;
        while handle.now() < until {
            handle
                .sleep_until((handle.now() + sample_every).min(until))
                .await;
            match resident_kib() {
                Some(kib) => rss_kib.push(kib),
                None => rss_unreadable += 1,
            }
            if print {
                println!(
                    "{BACKEND} t={:>5}s rss={:?} KiB requests={} echoed={} events_sent={} events_read={} streams={}/{} disconnects={} live_handlers={} errors={} connect_errors={}",
                    handle.now().duration_since(started).as_secs(),
                    rss_kib.last(),
                    counters.requests.load(Ordering::Relaxed),
                    counters.echoed_bytes.load(Ordering::Relaxed),
                    counters.events_sent.load(Ordering::Relaxed),
                    counters.events_read.load(Ordering::Relaxed),
                    counters.streams_opened.load(Ordering::Relaxed),
                    counters.streams_left.load(Ordering::Relaxed),
                    counters.disconnects.load(Ordering::Relaxed),
                    counters.live_handlers.load(Ordering::SeqCst),
                    counters.errors(),
                    counters.connect_errors(),
                );
            }
        }
        join_load(load, &counters).await;
        server.shutdown(Duration::from_secs(10)).await;
        // Shutdown cancels the request scopes; the tasks on them drop at their next poll, on whichever worker has them.
        let clock = RuntimeHandle::current();
        for _ in 0..200 {
            if counters.live_handlers.load(Ordering::SeqCst) == 0 {
                break;
            }
            clock
                .sleep_until(clock.now() + Duration::from_millis(10))
                .await;
        }
        Totals {
            requests: counters.requests.load(Ordering::Relaxed),
            events_read: counters.events_read.load(Ordering::Relaxed),
            streams_opened: counters.streams_opened.load(Ordering::Relaxed),
            disconnects: counters.disconnects.load(Ordering::Relaxed),
            errors: counters.errors(),
            connect_errors: counters.connect_errors(),
            live_handlers: counters.live_handlers.load(Ordering::SeqCst),
            rss_kib,
            rss_unreadable,
            judge_growth: duration >= GROWTH_JUDGED_FROM,
            first_errors: counters
                .first_errors
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone(),
        }
    })
}

/// A runtime of the backend this build uses, for tests of the harness itself.
pub fn runtime() -> backend::Runtime {
    backend::Runtime::multi_thread(2).expect("a runtime")
}

/// Runs the disconnect load against an address nobody listens on, and returns how many connects it counted as failed.
pub fn run_disconnects_against_nothing(duration: Duration) -> u64 {
    let runtime = runtime();
    let handle = runtime.handle();
    let counters = Arc::new(Counters::default());
    runtime.block_on(async {
        // Bind and drop a listener to get a port nothing is listening on.
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).expect("a port");
        let addr = listener.local_addr().expect("an address");
        drop(listener);
        let until = handle.now() + duration;
        disconnect_loop(handle.clone(), addr, Arc::clone(&counters), until, 1).await;
    });
    counters.connect_errors()
}
