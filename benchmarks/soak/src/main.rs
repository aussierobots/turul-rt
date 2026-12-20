//! Soak load against one server for a fixed time: keep-alive requests, a streaming echo, long-lived event streams
//! that readers leave at random, and clients that vanish mid-request. It prints a line every ten seconds with the
//! counters and the resident memory of the process, and exits non-zero when anything failed, when a handler was
//! leaked, or when memory kept growing after the warm-up.
//!
//! `cargo run --release -p turul-rt-soak -- SECONDS` (tokio) or with `--no-default-features --features native`.

use std::future::poll_fn;
use std::pin::Pin;
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::Duration;

#[cfg(feature = "native")]
use turul_http::NativeConnector as Connector;
#[cfg(not(feature = "native"))]
use turul_http::TokioConnector as Connector;
use turul_http::hyper::{Client, ClientConfig, Config, Server};
use turul_http::{Body, HttpClient, Request, RequestContext, Response, SendOptions, Uri};
use turul_rt::RuntimeHandle;
#[cfg(feature = "native")]
use turul_rt_native as backend;
#[cfg(not(feature = "native"))]
use turul_rt_tokio as backend;
use turul_sse::{Decoder, Event, EventStream, StreamConfig};

#[derive(Default)]
struct Counters {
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
}

impl Counters {
    /// A failed connect is the host running out of ports or descriptors, and is counted apart from a protocol or
    /// payload failure.
    fn failed(&self, error: &turul_http::HttpError) {
        let counter = if matches!(error, turul_http::HttpError::Connect(_)) {
            &self.connect_errors
        } else {
            &self.errors
        };
        counter.fetch_add(1, Ordering::Relaxed);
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

fn time_wait() -> usize {
    let out = Command::new("netstat")
        .args(["-an", "-p", "tcp"])
        .output()
        .expect("netstat runs");
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter(|line| line.contains("TIME_WAIT"))
        .count()
}

fn resident_kib() -> u64 {
    let pid = std::process::id().to_string();
    Command::new("ps")
        .args(["-o", "rss=", "-p", &pid])
        .output()
        .ok()
        .and_then(|out| String::from_utf8(out.stdout).ok())
        .and_then(|text| text.trim().parse().ok())
        .unwrap_or(0)
}

/// A cheap, repeatable pseudo-random sequence: the soak must not depend on a random-number crate.
fn next(seed: &mut u64) -> u64 {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 7;
    *seed ^= *seed << 17;
    *seed
}

async fn serve_request(
    counters: Arc<Counters>,
    request: Request<Body>,
    cx: RequestContext,
) -> Response<Body> {
    let _live = Live::new(&counters);
    match request.uri().path() {
        "/echo" => {
            let bytes = request
                .into_body()
                .collect(1 << 20)
                .await
                .unwrap_or_default();
            counters
                .echoed_bytes
                .fetch_add(bytes.len() as u64, Ordering::Relaxed);
            Response::new(Body::from(bytes))
        }
        "/events" => {
            let (sender, body) = EventStream::channel(
                StreamConfig {
                    keep_alive: Duration::from_millis(500),
                    ..StreamConfig::default()
                },
                cx.shutdown(),
            );
            let counters = Arc::clone(&counters);
            cx.spawn(async move {
                let _live = Live::new(&counters);
                let runtime = RuntimeHandle::current();
                let mut index = 0u64;
                loop {
                    runtime
                        .sleep_until(runtime.now() + Duration::from_millis(20))
                        .await;
                    let event = Event {
                        id: Some(index.to_string()),
                        data: "x".repeat(200),
                        ..Event::default()
                    };
                    if sender.send(&event).await.is_err() {
                        return;
                    }
                    counters.events_sent.fetch_add(1, Ordering::Relaxed);
                    index += 1;
                }
            });
            Response::new(body)
        }
        "/hold" => std::future::pending().await,
        _ => Response::new(Body::from("ok")),
    }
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
        match client.send(request, SendOptions::default()).await {
            Ok(response) => match response.into_body().collect(1 << 20).await {
                Ok(body) if !post || body.len() == payload.len() => {
                    counters.requests.fetch_add(1, Ordering::Relaxed);
                }
                _ => {
                    counters.errors.fetch_add(1, Ordering::Relaxed);
                }
            },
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
        counters.streams_opened.fetch_add(1, Ordering::Relaxed);
        let mut body = response.into_body();
        let mut decoder = Decoder::with_limit(1 << 20);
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
                    if let Ok(data) = frame.into_data() {
                        match decoder.push(data) {
                            Ok(items) => {
                                counters
                                    .events_read
                                    .fetch_add(items.len() as u64, Ordering::Relaxed);
                            }
                            Err(_) => {
                                counters.errors.fetch_add(1, Ordering::Relaxed);
                            }
                        }
                    }
                }
                Ok(_) => break,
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
        if let Ok(stream) =
            backend::net::TcpStream::connect(&addr.ip().to_string(), addr.port()).await
        {
            let mut stream = stream;
            let bytes: &[u8] = match next(&mut seed) % 3 {
                0 => b"GET /hold HTTP/1.1\r\nHost: s\r\n\r\n",
                1 => b"POST /echo HTTP/1.1\r\nHost: s\r\nContent-Length: 1000\r\n\r\nabc",
                _ => b"GET /ho",
            };
            let mut written = 0;
            while written < bytes.len() {
                match poll_fn(|cx| {
                    futures_io::AsyncWrite::poll_write(Pin::new(&mut stream), cx, &bytes[written..])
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
        // Every closed connection holds a port in TIME_WAIT for a minute on this host; the pace keeps the churn of
        // both soaks below what the ephemeral range can absorb.
        runtime
            .sleep_until(runtime.now() + Duration::from_millis(100))
            .await;
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let seconds: u64 = std::env::args()
        .nth(1)
        .and_then(|arg| arg.parse().ok())
        .unwrap_or(60);
    #[cfg(feature = "native")]
    let (runtime, name) = (backend::Runtime::multi_thread(4)?, "native");
    #[cfg(not(feature = "native"))]
    let (runtime, name) = (backend::Runtime::multi_thread(4)?, "tokio");
    let handle = runtime.handle();
    let counters = Arc::new(Counters::default());
    let failed = runtime.block_on(async {
        let listener = backend::net::TcpListener::bind(([127, 0, 0, 1], 0).into()).await?;
        let shared = Arc::clone(&counters);
        let service = move |request: Request<Body>, cx: RequestContext| serve_request(Arc::clone(&shared), request, cx);
        let server = Server::bind(listener, service, Config::default(), &handle)?;
        let addr = server.local_addr();
        let client = Arc::new(Client::new(Connector, &handle, ClientConfig::default()));
        let until = handle.now() + Duration::from_secs(seconds);
        let mut load = Vec::new();
        for index in 0..32u64 {
            load.push(handle.spawn(request_loop(handle.clone(), Arc::clone(&client), addr, Arc::clone(&counters), until, 0x9E37_79B9 + index)));
        }
        for index in 0..16u64 {
            load.push(handle.spawn(stream_loop(handle.clone(), Arc::clone(&client), addr, Arc::clone(&counters), until, 0xABCD_1234 + index)));
        }
        for index in 0..8u64 {
            load.push(handle.spawn(disconnect_loop(handle.clone(), addr, Arc::clone(&counters), until, 0x1357_9BDF + index)));
        }
        let started = handle.now();
        let mut samples: Vec<u64> = Vec::new();
        while handle.now() < until {
            handle.sleep_until((handle.now() + Duration::from_secs(10)).min(until)).await;
            let rss = resident_kib();
            samples.push(rss);
            println!(
                "{name} t={:>5}s rss={rss} KiB requests={} echoed={} events_sent={} events_read={} streams={}/{} disconnects={} live_handlers={} errors={} connect_errors={} time_wait={}",
                handle.now().duration_since(started).as_secs(),
                counters.requests.load(Ordering::Relaxed),
                counters.echoed_bytes.load(Ordering::Relaxed),
                counters.events_sent.load(Ordering::Relaxed),
                counters.events_read.load(Ordering::Relaxed),
                counters.streams_opened.load(Ordering::Relaxed),
                counters.streams_left.load(Ordering::Relaxed),
                counters.disconnects.load(Ordering::Relaxed),
                counters.live_handlers.load(Ordering::SeqCst),
                counters.errors.load(Ordering::Relaxed),
                counters.connect_errors.load(Ordering::Relaxed),
                time_wait(),
            );
        }
        for task in load {
            let _ = task.await;
        }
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
        let live = counters.live_handlers.load(Ordering::SeqCst);
        let errors = counters.errors.load(Ordering::Relaxed);
        // Growth between the first quarter of the run and the end, once the allocator has settled.
        let settled = samples.get(samples.len() / 4).copied().unwrap_or(0).max(1);
        let last = samples.last().copied().unwrap_or(0);
        let growth = last as f64 / settled as f64;
        let connect_errors = counters.connect_errors.load(Ordering::Relaxed);
        println!("{name} done: errors={errors} connect_errors={connect_errors} live_handlers={live} rss_settled={settled} KiB rss_end={last} KiB growth={growth:.3}x");
        Ok::<_, Box<dyn std::error::Error>>(errors != 0 || connect_errors != 0 || live != 0 || growth > 1.25)
    })?;
    if failed {
        return Err("the soak failed: errors, leaked handlers, or memory growth".into());
    }
    Ok(())
}
