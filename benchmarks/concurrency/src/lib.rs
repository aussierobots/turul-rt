//! A server with several kinds of work behind it, and a load driver that checks every answer.
//!
//! The server answers `/immediate`, `/timer` (a 5 ms wait), `/json` (a small request and reply), `/cpu` (a fixed
//! amount of computing), `/fanout` (eight short tasks joined), `/events` (a finite event stream), `/slow` (a long wait,
//! for cancelling) and `/stats` (handlers in flight). The driver runs ACTIVE clients, each on its own connection with
//! one request at a time, checks the status and the content of every answer against what the work must produce, and
//! classifies every failure, so a run that went wrong cannot read as a fast one.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::Duration;

#[cfg(feature = "native")]
use turul_http::NativeConnector as Connector;
#[cfg(not(feature = "native"))]
use turul_http::TokioConnector as Connector;
use turul_http::hyper::{Client, ClientConfig};
use turul_http::{
    Body, HttpClient, HttpError, Request, RequestContext, Response, SendOptions, StatusCode, Uri,
};
use turul_rt::{CancellationToken, RuntimeHandle};
#[cfg(feature = "native")]
use turul_rt_native as backend;
#[cfg(not(feature = "native"))]
use turul_rt_tokio as backend;
use turul_sse::{Decoder, Event, EventStream, Item, StreamConfig};

#[cfg(feature = "native")]
pub const BACKEND: &str = "native";
#[cfg(not(feature = "native"))]
pub const BACKEND: &str = "tokio";

pub use backend::Runtime;

pub const TIMER_WAIT: Duration = Duration::from_millis(5);
const SLOW_WAIT: Duration = Duration::from_millis(200);
const REQUEST_LIMIT: Duration = Duration::from_secs(10);
pub const CPU_ROUNDS: u64 = 20_000;
const FANOUT_TASKS: u64 = 8;
const FANOUT_ROUNDS: u64 = 100;
const EVENT_DATA: usize = 64;
/// How long a client waits after a failed operation before its next one.
const FAILURE_PAUSE: Duration = Duration::from_millis(250);

/// Failures in the first this-many milliseconds of a run are counted apart from the rest.
const EARLY: Duration = Duration::from_secs(2);

/// A fixed amount of computing whose result the caller can check.
pub fn work(seed: u64, rounds: u64) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325 ^ seed;
    for index in 0..rounds {
        hash ^= index & 0xff;
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

/// A small JSON request body.
pub fn json_body(id: u64) -> String {
    format!(
        "{{\"id\":{id},\"name\":\"item-{id}\",\"tags\":[\"alpha\",\"beta\",\"gamma\"],\"note\":\"{}\"}}",
        "n".repeat(120)
    )
}

/// The reply to `json_body`: its id, its length and the sum of its bytes.
pub fn json_reply(body: &[u8]) -> String {
    let text = String::from_utf8_lossy(body);
    let id: u64 = text
        .split("\"id\":")
        .nth(1)
        .map(|rest| {
            rest.chars()
                .take_while(char::is_ascii_digit)
                .collect::<String>()
        })
        .and_then(|digits| digits.parse().ok())
        .unwrap_or(0);
    let sum = body.iter().map(|byte| u64::from(*byte)).sum::<u64>() % 65_521;
    format!("{{\"id\":{id},\"bytes\":{},\"sum\":{sum}}}", body.len())
}

fn fanout_total(seed: u64) -> u64 {
    (0..FANOUT_TASKS).fold(0u64, |total, index| {
        total.wrapping_add(work(seed + index, FANOUT_ROUNDS))
    })
}

/// How the server answers wrongly, on purpose, so the driver's checks can be tested.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    None,
    Status,
    Content,
    StreamEndsEarly,
    StreamSkips,
}

#[derive(Default)]
pub struct Stats {
    live: AtomicUsize,
    served: AtomicU64,
}

impl Stats {
    pub fn served(&self) -> u64 {
        self.served.load(Ordering::Relaxed)
    }
}

struct InFlight<'a>(&'a Stats);

impl Drop for InFlight<'_> {
    fn drop(&mut self) {
        self.0.live.fetch_sub(1, Ordering::SeqCst);
        self.0.served.fetch_add(1, Ordering::Relaxed);
    }
}

fn query(request: &Request<Body>, key: &str) -> u64 {
    request
        .uri()
        .query()
        .and_then(|query| {
            query
                .split('&')
                .find_map(|pair| pair.strip_prefix(key)?.strip_prefix('='))
        })
        .and_then(|value| value.parse().ok())
        .unwrap_or(0)
}

fn text(body: impl Into<String>) -> Response<Body> {
    Response::new(Body::from(body.into()))
}

/// The server's one handler.
pub async fn handle(
    runtime: RuntimeHandle,
    stats: Arc<Stats>,
    fault: Fault,
    request: Request<Body>,
    cx: RequestContext,
) -> Response<Body> {
    let path = request.uri().path().to_owned();
    if path == "/stats" {
        return text(format!("live={}", stats.live.load(Ordering::SeqCst)));
    }
    stats.live.fetch_add(1, Ordering::SeqCst);
    let _in_flight = InFlight(&stats);
    let mut response = match path.as_str() {
        "/timer" => {
            runtime.sleep_until(runtime.now() + TIMER_WAIT).await;
            text("ok")
        }
        "/slow" => {
            runtime.sleep_until(runtime.now() + SLOW_WAIT).await;
            text("ok")
        }
        "/json" => {
            let body = request
                .into_body()
                .collect(1 << 16)
                .await
                .unwrap_or_default();
            let mut response = text(json_reply(&body));
            response
                .headers_mut()
                .insert("content-type", "application/json".parse().expect("a value"));
            response
        }
        "/cpu" => text(format!(
            "{:016x}",
            work(query(&request, "seed"), CPU_ROUNDS)
        )),
        "/fanout" => {
            let seed = query(&request, "seed");
            let tasks: Vec<_> = (0..FANOUT_TASKS)
                .map(|index| cx.spawn(async move { work(seed + index, FANOUT_ROUNDS) }))
                .collect();
            let mut total = 0u64;
            for task in tasks {
                total = total.wrapping_add(task.await.unwrap_or(0));
            }
            text(total.to_string())
        }
        "/events" => return events(&runtime, fault, &request, &cx),
        _ => text("ok"),
    };
    match fault {
        Fault::Status if path != "/slow" => {
            *response.status_mut() = StatusCode::INTERNAL_SERVER_ERROR
        }
        Fault::Content if path != "/slow" => {
            *response.body_mut() = Body::from("wrong");
        }
        _ => {}
    }
    response
}

fn events(
    runtime: &RuntimeHandle,
    fault: Fault,
    request: &Request<Body>,
    cx: &RequestContext,
) -> Response<Body> {
    let (count, interval) = (query(request, "count"), query(request, "interval_ms"));
    let (sender, body) = EventStream::channel(
        StreamConfig {
            keep_alive: Duration::from_secs(60),
            ..StreamConfig::default()
        },
        cx.shutdown(),
    );
    let runtime = runtime.clone();
    cx.spawn(async move {
        let start = runtime.now();
        let count = if fault == Fault::StreamEndsEarly {
            count / 2
        } else {
            count
        };
        for index in 0..count {
            runtime
                .sleep_until(start + Duration::from_millis(index * interval))
                .await;
            let id = if fault == Fault::StreamSkips && index == 1 {
                99
            } else {
                index
            };
            let event = Event {
                id: Some(id.to_string()),
                data: "x".repeat(EVENT_DATA),
                ..Event::default()
            };
            if sender.send(&event).await.is_err() {
                return;
            }
        }
    });
    let mut response = Response::new(body);
    response.headers_mut().insert(
        "content-type",
        "text/event-stream".parse().expect("a value"),
    );
    response
}

/// What a client asks of the server.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Workload {
    Immediate,
    /// One immediate request for each client, and no more: a burst of connections and nothing after it.
    Once,
    /// An immediate answer on a connection used once: every request connects, is answered and closes.
    Fresh,
    Timer,
    Json,
    Cpu,
    Fanout,
    /// Long-lived subscriptions: 100 events, 50 ms apart.
    Events,
    /// A mix of every kind, including short streams and requests cancelled in flight.
    Mixed,
}

impl Workload {
    pub fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "immediate" => Self::Immediate,
            "once" => Self::Once,
            "fresh" => Self::Fresh,
            "timer" => Self::Timer,
            "json" => Self::Json,
            "cpu" => Self::Cpu,
            "fanout" => Self::Fanout,
            "events" => Self::Events,
            "mixed" => Self::Mixed,
            _ => return None,
        })
    }

    fn pick(self, seed: &mut u64) -> Op {
        match self {
            Self::Immediate | Self::Once => Op::Immediate,
            Self::Fresh => Op::Fresh,
            Self::Timer => Op::Timer,
            Self::Json => Op::Json,
            Self::Cpu => Op::Cpu,
            Self::Fanout => Op::Fanout,
            Self::Events => Op::Stream {
                count: 100,
                interval_ms: 50,
            },
            Self::Mixed => match next(seed) % 100 {
                0..35 => Op::Immediate,
                35..50 => Op::Timer,
                50..65 => Op::Json,
                65..75 => Op::Cpu,
                75..85 => Op::Fanout,
                85..93 => Op::Stream {
                    count: 3,
                    interval_ms: 10,
                },
                _ => Op::Cancel,
            },
        }
    }
}

#[derive(Clone, Copy)]
enum Op {
    Immediate,
    Fresh,
    Timer,
    Json,
    Cpu,
    Fanout,
    Stream { count: u64, interval_ms: u64 },
    Cancel,
}

fn next(seed: &mut u64) -> u64 {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 7;
    *seed ^= *seed << 17;
    *seed
}

/// Why an operation failed, as a class and a detail.
struct Failure {
    class: String,
    detail: String,
}

impl Failure {
    fn new(class: &str, detail: impl Into<String>) -> Self {
        Self {
            class: class.to_owned(),
            detail: detail.into(),
        }
    }

    fn of(error: &HttpError) -> Self {
        let class = match error {
            HttpError::Connect(source) => format!("connect/{:?}", source.kind()),
            HttpError::Timeout => "timeout".to_owned(),
            HttpError::Cancelled => "cancelled".to_owned(),
            HttpError::Protocol(_) => "protocol".to_owned(),
            HttpError::Body(_) => "body".to_owned(),
            HttpError::InvalidRequest(_) => "invalid".to_owned(),
        };
        Self {
            class,
            detail: chain(error),
        }
    }
}

/// An error and everything beneath it, outermost first.
fn chain(error: &dyn std::error::Error) -> String {
    let mut text = error.to_string();
    let mut source = error.source();
    while let Some(next) = source {
        text.push_str(" <- ");
        text.push_str(&next.to_string());
        source = next.source();
    }
    text
}

struct Done {
    micros: Option<u64>,
    lateness: Vec<u64>,
    events: u64,
    cancelled: bool,
}

fn uri(addr: std::net::SocketAddr, path: &str) -> Uri {
    format!("http://{addr}{path}").parse().expect("a valid uri")
}

fn options(runtime: &RuntimeHandle) -> SendOptions {
    SendOptions {
        deadline: Some(runtime.now() + REQUEST_LIMIT),
        cancel: None,
    }
}

async fn read_all(
    runtime: &RuntimeHandle,
    response: Response<Body>,
) -> Result<(StatusCode, Vec<u8>), Failure> {
    let status = response.status();
    match runtime
        .timeout(REQUEST_LIMIT, response.into_body().collect(1 << 20))
        .await
    {
        Ok(Ok(body)) => Ok((status, body.to_vec())),
        Ok(Err(error)) => Err(Failure::new("body", error.to_string())),
        Err(_) => Err(Failure::new("timeout", "the body did not finish")),
    }
}

async fn plain(
    runtime: &RuntimeHandle,
    client: &Client<Connector>,
    request: Request<Body>,
    expected: &[u8],
) -> Result<Done, Failure> {
    let began = runtime.now();
    let response = client
        .send(request, options(runtime))
        .await
        .map_err(|error| Failure::of(&error))?;
    let (status, body) = read_all(runtime, response).await?;
    if status != StatusCode::OK {
        return Err(Failure::new("status", format!("{status}")));
    }
    if body != expected {
        return Err(Failure::new(
            "content",
            format!(
                "{} bytes where {} were expected",
                body.len(),
                expected.len()
            ),
        ));
    }
    Ok(Done {
        micros: Some(runtime.now().duration_since(began).as_micros() as u64),
        lateness: Vec::new(),
        events: 0,
        cancelled: false,
    })
}

async fn stream(
    runtime: &RuntimeHandle,
    client: &Client<Connector>,
    addr: std::net::SocketAddr,
    count: u64,
    interval_ms: u64,
) -> Result<Done, Failure> {
    let request = Request::builder()
        .uri(uri(
            addr,
            &format!("/events?count={count}&interval_ms={interval_ms}"),
        ))
        .body(Body::empty())
        .expect("a request");
    let response = client
        .send(request, options(runtime))
        .await
        .map_err(|error| Failure::of(&error))?;
    let is_stream = response
        .headers()
        .get("content-type")
        .is_some_and(|value| value == "text/event-stream");
    if response.status() != StatusCode::OK || !is_stream {
        return Err(Failure::new(
            "status",
            format!(
                "{} as {:?}",
                response.status(),
                response.headers().get("content-type")
            ),
        ));
    }
    let mut body = response.into_body();
    let mut decoder = Decoder::new();
    let (mut seen, mut first, mut lateness) = (0u64, None, Vec::new());
    let stall = Duration::from_millis(interval_ms * 20) + Duration::from_secs(5);
    loop {
        let frame = runtime
            .timeout(
                stall,
                std::future::poll_fn(|cx| {
                    http_body::Body::poll_frame(std::pin::Pin::new(&mut body), cx)
                }),
            )
            .await
            .map_err(|_| {
                Failure::new("stream", format!("stalled after {seen} of {count} events"))
            })?;
        let arrived = runtime.now();
        match frame {
            None => break,
            Some(Err(error)) => {
                return Err(Failure::new(
                    "stream",
                    format!("body failed after {seen} events: {error}"),
                ));
            }
            Some(Ok(frame)) => {
                let Ok(data) = frame.into_data() else {
                    continue;
                };
                let items = decoder
                    .push(data)
                    .map_err(|error| Failure::new("stream", error.to_string()))?;
                for item in items {
                    let Item::Event(event) = item else { continue };
                    if event.id.as_deref() != Some(seen.to_string().as_str())
                        || event.data.len() != EVENT_DATA
                    {
                        return Err(Failure::new(
                            "stream",
                            format!("event {:?} where {seen} was expected", event.id),
                        ));
                    }
                    let first = *first.get_or_insert(arrived);
                    let due = first + Duration::from_millis(seen * interval_ms);
                    lateness.push(arrived.saturating_duration_since(due).as_micros() as u64);
                    seen += 1;
                }
            }
        }
    }
    if seen != count {
        return Err(Failure::new(
            "stream",
            format!("ended after {seen} of {count} events"),
        ));
    }
    Ok(Done {
        micros: None,
        lateness,
        events: seen,
        cancelled: false,
    })
}

async fn cancel(
    runtime: &RuntimeHandle,
    client: &Client<Connector>,
    addr: std::net::SocketAddr,
    seed: &mut u64,
) -> Result<Done, Failure> {
    let token = CancellationToken::new();
    let later = token.clone();
    let after = Duration::from_millis(1 + next(seed) % 3);
    let timer = runtime.clone();
    let canceller = runtime.spawn(async move {
        timer.sleep_until(timer.now() + after).await;
        later.cancel();
    });
    let request = Request::builder()
        .uri(uri(addr, "/slow"))
        .body(Body::empty())
        .expect("a request");
    let options = SendOptions {
        deadline: Some(runtime.now() + REQUEST_LIMIT),
        cancel: Some(token),
    };
    let outcome = client.send(request, options).await;
    let _ = canceller.await;
    match outcome {
        Err(HttpError::Cancelled) => Ok(Done {
            micros: None,
            lateness: Vec::new(),
            events: 0,
            cancelled: true,
        }),
        Ok(_) => Err(Failure::new(
            "cancel",
            "a request cancelled after a few milliseconds was answered",
        )),
        Err(error) => Err(Failure::of(&error)),
    }
}

async fn execute(
    runtime: &RuntimeHandle,
    client: &Client<Connector>,
    addr: std::net::SocketAddr,
    op: Op,
    seed: &mut u64,
) -> Result<Done, Failure> {
    let get = |path: String| {
        Request::builder()
            .uri(uri(addr, &path))
            .body(Body::empty())
            .expect("a request")
    };
    match op {
        Op::Immediate => plain(runtime, client, get("/immediate".into()), b"ok").await,
        Op::Fresh => {
            let request = Request::builder()
                .uri(uri(addr, "/immediate"))
                .header("connection", "close")
                .body(Body::empty())
                .expect("a request");
            plain(runtime, client, request, b"ok").await
        }
        Op::Timer => plain(runtime, client, get("/timer".into()), b"ok").await,
        Op::Json => {
            let body = json_body(next(seed) % 1_000_000);
            let expected = json_reply(body.as_bytes());
            let request = Request::builder()
                .method("POST")
                .uri(uri(addr, "/json"))
                .body(Body::from(body))
                .expect("a request");
            plain(runtime, client, request, expected.as_bytes()).await
        }
        Op::Cpu => {
            let value = next(seed) % 1_000_000;
            plain(
                runtime,
                client,
                get(format!("/cpu?seed={value}")),
                format!("{:016x}", work(value, CPU_ROUNDS)).as_bytes(),
            )
            .await
        }
        Op::Fanout => {
            let value = next(seed) % 1_000_000;
            plain(
                runtime,
                client,
                get(format!("/fanout?seed={value}")),
                fanout_total(value).to_string().as_bytes(),
            )
            .await
        }
        Op::Stream { count, interval_ms } => {
            stream(runtime, client, addr, count, interval_ms).await
        }
        Op::Cancel => cancel(runtime, client, addr, seed).await,
    }
}

/// What one client saw.
#[derive(Default)]
struct Seen {
    micros: Vec<u64>,
    first: Option<u64>,
    lateness: Vec<u64>,
    events: u64,
    cancelled: u64,
    /// When each failure began, which operation of the client it was (0 is the first, which connects) and why.
    failures: Vec<(Duration, u64, Failure)>,
}

/// One client's place in a run.
struct Plan {
    addr: std::net::SocketAddr,
    workload: Workload,
    started: turul_rt::Instant,
    measured_from: turul_rt::Instant,
    until: turul_rt::Instant,
    delay: Duration,
    seed: u64,
}

async fn client_loop(runtime: RuntimeHandle, plan: Plan) -> Seen {
    let Plan {
        addr,
        workload,
        started,
        measured_from,
        until,
        delay,
        mut seed,
    } = plan;
    runtime.sleep_until(runtime.now() + delay).await;
    let mut attempted = 0u64;
    let client = Client::new(Connector, &runtime, ClientConfig::default());
    let mut seen = Seen::default();
    while runtime.now() < until {
        let began = runtime.now();
        let op = workload.pick(&mut seed);
        attempted += 1;
        let last = workload == Workload::Once;
        match execute(&runtime, &client, addr, op, &mut seed).await {
            Ok(done) => {
                let micros = done
                    .micros
                    .map(|_| runtime.now().duration_since(began).as_micros() as u64);
                if seen.first.is_none() {
                    seen.first = micros;
                }
                if began >= measured_from {
                    seen.micros.extend(micros);
                    seen.lateness.extend(done.lateness);
                    seen.events += done.events;
                    seen.cancelled += u64::from(done.cancelled);
                }
            }
            Err(failure) => {
                seen.failures
                    .push((began.duration_since(started), attempted - 1, failure));
                // A client that fails backs off, as a real one does, so that a burst of failures does not become a storm
                // of reconnects that uses up the host's ephemeral ports and fails for that reason instead.
                if !last {
                    runtime.sleep_until(runtime.now() + FAILURE_PAUSE).await;
                }
            }
        }
        if last {
            break;
        }
    }
    seen
}

/// The result of a run.
pub struct Report {
    pub operations: u64,
    pub per_second: u64,
    pub micros: Vec<u64>,
    pub first: Vec<u64>,
    pub lateness: Vec<u64>,
    pub events: u64,
    pub cancelled: u64,
    pub early_failures: u64,
    pub late_failures: u64,
    pub classes: BTreeMap<String, u64>,
    pub first_details: Vec<String>,
    /// Handlers still running on the server a few seconds after the load stopped, or `None` if it could not say.
    pub server_live_after: Option<usize>,
}

impl Report {
    pub fn failures(&self) -> u64 {
        self.early_failures + self.late_failures
    }

    /// The failures of one class, whichever stage of a client's run they came in.
    pub fn class_count(&self, class: &str) -> u64 {
        self.classes
            .iter()
            .filter(|(name, _)| name.split('@').next() == Some(class))
            .map(|(_, count)| count)
            .sum()
    }
}

pub fn percentile(sorted: &[u64], fraction: f64) -> u64 {
    if sorted.is_empty() {
        return 0;
    }
    sorted[((sorted.len() as f64 - 1.0) * fraction).round() as usize]
}

/// Runs ACTIVE clients for `seconds` against the server at `addr`. Latencies count from `warm_up` on, failures from the
/// start. The clients' first requests are spread over `ramp`; with none they all start at once.
pub async fn drive(
    runtime: RuntimeHandle,
    addr: std::net::SocketAddr,
    workload: Workload,
    active: usize,
    seconds: u64,
    warm_up: Duration,
    ramp: Duration,
) -> Report {
    let started = runtime.now();
    let until = started + Duration::from_secs(seconds);
    let measured_from = started + warm_up;
    let clients: Vec<_> = (0..active)
        .map(|index| {
            let delay = ramp.mul_f64(index as f64 / active.max(1) as f64);
            runtime.spawn(client_loop(
                runtime.clone(),
                Plan {
                    addr,
                    workload,
                    started,
                    measured_from,
                    until,
                    delay,
                    seed: 0x9E37_79B9 + index as u64,
                },
            ))
        })
        .collect();
    let mut report = Report {
        operations: 0,
        per_second: 0,
        micros: Vec::new(),
        first: Vec::new(),
        lateness: Vec::new(),
        events: 0,
        cancelled: 0,
        early_failures: 0,
        late_failures: 0,
        classes: BTreeMap::new(),
        first_details: Vec::new(),
        server_live_after: None,
    };
    for client in clients {
        let mut note = |class: &str, at: Duration, operation: u64, detail: &str| {
            // A failure of a client's first operation is one that connected; later ones were on a connection in use.
            let stage = if operation == 0 { "first" } else { "later" };
            *report
                .classes
                .entry(format!("{class}@{stage}"))
                .or_default() += 1;
            if report.first_details.len() < 12 {
                report.first_details.push(format!(
                    "t={}ms op={operation} {class}: {detail}",
                    at.as_millis()
                ));
            }
        };
        match client.await {
            Ok(seen) => {
                for (at, operation, failure) in &seen.failures {
                    note(&failure.class, *at, *operation, &failure.detail);
                    if *at < EARLY {
                        report.early_failures += 1;
                    } else {
                        report.late_failures += 1;
                    }
                }
                report.micros.extend(seen.micros);
                report.first.extend(seen.first);
                report.lateness.extend(seen.lateness);
                report.events += seen.events;
                report.cancelled += seen.cancelled;
            }
            Err(error) => {
                note("load", Duration::ZERO, 0, &error.to_string());
                report.late_failures += 1;
            }
        }
    }
    report.micros.sort_unstable();
    report.first.sort_unstable();
    report.lateness.sort_unstable();
    report.operations = report.micros.len() as u64;
    let measured = seconds.saturating_sub(warm_up.as_secs()).max(1);
    report.per_second = report.micros.len() as u64 / measured;
    report.server_live_after = live_after(&runtime, addr).await;
    report
}

/// Polls `/stats` until the server has no handler in flight, for up to three seconds. A handler that is still running
/// then leaked.
async fn live_after(runtime: &RuntimeHandle, addr: std::net::SocketAddr) -> Option<usize> {
    let client = Client::new(Connector, runtime, ClientConfig::default());
    let mut live = None;
    for _ in 0..30 {
        let request = Request::builder()
            .uri(uri(addr, "/stats"))
            .body(Body::empty())
            .ok()?;
        let response = client.send(request, options(runtime)).await.ok()?;
        let (_, body) = read_all(runtime, response).await.ok()?;
        live = String::from_utf8_lossy(&body)
            .strip_prefix("live=")?
            .parse()
            .ok();
        if live == Some(0) {
            break;
        }
        runtime
            .sleep_until(runtime.now() + Duration::from_millis(100))
            .await;
    }
    live
}

/// Binds a server of this backend on a loopback port, with no connection cap, and returns it with its statistics. With
/// `deadlines` off it has neither a request timeout nor a header-read timeout, which removes two timers per request.
pub async fn start(
    runtime: &RuntimeHandle,
    fault: Fault,
    deadlines: bool,
) -> std::io::Result<(turul_http::hyper::Server, Arc<Stats>)> {
    let listener = backend::net::TcpListener::bind(([127, 0, 0, 1], 0).into()).await?;
    let stats = Arc::new(Stats::default());
    let (waiting, shared) = (runtime.clone(), Arc::clone(&stats));
    let service = move |request: Request<Body>, cx: RequestContext| {
        handle(waiting.clone(), Arc::clone(&shared), fault, request, cx)
    };
    let mut config = turul_http::hyper::Config {
        max_connections: None,
        ..turul_http::hyper::Config::default()
    };
    if !deadlines {
        config.request_timeout = None;
        config.header_read_timeout = None;
    }
    let server = turul_http::hyper::Server::bind(listener, service, config, runtime)?;
    Ok((server, stats))
}

/// How the timers of a timer-only run expire.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Expiry {
    /// Every task sleeps 5 ms from the same instant, so they all expire together.
    Together,
    /// Every sleep lasts 5 ms plus up to 5 ms more, chosen at random.
    Random,
}

/// The result of a timer-only run: sleeps completed, per second, and how late they woke (microseconds).
pub struct TimerReport {
    pub sleeps: u64,
    pub per_second: u64,
    pub late_p50: u64,
    pub late_p99: u64,
    pub late_max: u64,
}

/// TASKS tasks, each sleeping again and again, with no HTTP at all: the cost of the runtime's timers alone.
pub async fn timer_only(
    runtime: RuntimeHandle,
    tasks: usize,
    seconds: u64,
    expiry: Expiry,
) -> TimerReport {
    let started = runtime.now();
    let until = started + Duration::from_secs(seconds);
    let measured_from = started + Duration::from_secs(1);
    let workers: Vec<_> = (0..tasks)
        .map(|index| {
            let runtime = runtime.clone();
            runtime.clone().spawn(async move {
                let mut seed = 0x9E37_79B9 + index as u64;
                let (mut sleeps, mut late) = (0u64, Vec::new());
                let mut due = started;
                while runtime.now() < until {
                    let wait = match expiry {
                        Expiry::Together => TIMER_WAIT,
                        Expiry::Random => {
                            TIMER_WAIT + Duration::from_micros(next(&mut seed) % 5_000)
                        }
                    };
                    // Together: each sleep ends on a shared grid, so every task's timer expires at one instant.
                    due = match expiry {
                        Expiry::Together => due + wait,
                        Expiry::Random => runtime.now() + wait,
                    };
                    runtime.sleep_until(due).await;
                    let now = runtime.now();
                    if now >= measured_from {
                        sleeps += 1;
                        late.push(now.saturating_duration_since(due).as_micros() as u64);
                    }
                }
                (sleeps, late)
            })
        })
        .collect();
    let (mut sleeps, mut late) = (0u64, Vec::new());
    for worker in workers {
        let (count, mut part) = worker.await.expect("a timer task ran");
        sleeps += count;
        late.append(&mut part);
    }
    late.sort_unstable();
    TimerReport {
        sleeps,
        per_second: sleeps / seconds.saturating_sub(1).max(1),
        late_p50: percentile(&late, 0.5),
        late_p99: percentile(&late, 0.99),
        late_max: late.last().copied().unwrap_or(0),
    }
}

/// The result of a pool study.
pub struct PoolReport {
    pub requests: u64,
    pub per_second: u64,
    pub p50: u64,
    pub p99: u64,
    pub idle_at_end: usize,
    pub failures: u64,
}

/// One client with ONE pool talks to AUTHORITIES servers, each request to the next authority in turn, from ACTIVE tasks.
/// With many authorities each is revisited rarely, so the pool holds about one idle connection for each, and every release
/// meets all of them. Every answer is checked.
pub async fn pool_study(
    runtime: RuntimeHandle,
    authorities: usize,
    active: usize,
    seconds: u64,
) -> PoolReport {
    let mut servers = Vec::with_capacity(authorities);
    for _ in 0..authorities {
        servers.push(
            start(&runtime, Fault::None, true)
                .await
                .expect("a server")
                .0,
        );
    }
    let addrs: Arc<Vec<std::net::SocketAddr>> =
        Arc::new(servers.iter().map(|server| server.local_addr()).collect());
    let client = Arc::new(Client::new(Connector, &runtime, ClientConfig::default()));
    let turn = Arc::new(AtomicU64::new(0));
    let started = runtime.now();
    let until = started + Duration::from_secs(seconds);
    let measured_from = started + Duration::from_secs(1);
    let tasks: Vec<_> = (0..active)
        .map(|_| {
            let (runtime, client, addrs, turn) = (runtime.clone(), Arc::clone(&client), Arc::clone(&addrs), Arc::clone(&turn));
            runtime.clone().spawn(async move {
                let (mut micros, mut failures) = (Vec::new(), 0u64);
                while runtime.now() < until {
                    let addr = addrs[(turn.fetch_add(1, Ordering::Relaxed) % addrs.len() as u64) as usize];
                    let began = runtime.now();
                    let request = Request::builder().uri(uri(addr, "/immediate")).body(Body::empty()).expect("a request");
                    let answered = match client.send(request, options(&runtime)).await {
                        Ok(response) => matches!(read_all(&runtime, response).await, Ok((StatusCode::OK, body)) if body == b"ok"),
                        Err(_) => false,
                    };
                    if !answered {
                        failures += 1;
                    } else if began >= measured_from {
                        micros.push(runtime.now().duration_since(began).as_micros() as u64);
                    }
                }
                (micros, failures)
            })
        })
        .collect();
    let (mut micros, mut failures) = (Vec::new(), 0);
    for task in tasks {
        let (mut part, failed) = task.await.expect("a client ran");
        micros.append(&mut part);
        failures += failed;
    }
    let idle_at_end = client.idle_connections();
    for server in servers {
        server.shutdown(Duration::from_secs(1)).await;
    }
    micros.sort_unstable();
    PoolReport {
        requests: micros.len() as u64,
        per_second: micros.len() as u64 / seconds.saturating_sub(1).max(1),
        p50: percentile(&micros, 0.5),
        p99: percentile(&micros, 0.99),
        idle_at_end,
        failures,
    }
}
