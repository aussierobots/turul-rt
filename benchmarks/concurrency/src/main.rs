//! Two measurements, each printed as one tab-separated line.
//!
//! `requests SECONDS ACTIVE [RAMP_MS]`: ACTIVE clients, each on its own connection, send one request at a time to a server whose
//! handler waits 5 ms before answering, so ACTIVE requests are in flight throughout. Prints the backend, ACTIVE, the
//! requests answered after a two-second warm-up, requests per second, and the median, 99th percentile and largest
//! latency in microseconds. RAMP_MS spreads the clients' first requests over that many milliseconds; by default all
//! start at once.
//!
//! `token SECONDS LIVE`: four tasks create and drop child tokens of one parent that already has LIVE children.
//! Prints the backend, LIVE and the nanoseconds one task spends per call.
//!
//! `cargo run --release -p turul-rt-concurrency -- requests 20 500` (tokio) or with
//! `--no-default-features --features native`.

use std::time::Duration;

#[cfg(feature = "native")]
use turul_http::NativeConnector as Connector;
#[cfg(not(feature = "native"))]
use turul_http::TokioConnector as Connector;
use turul_http::hyper::{Client, ClientConfig, Config, Server};
use turul_http::{Body, HttpClient, Request, RequestContext, Response, SendOptions, Uri};
use turul_rt::{CancellationToken, RuntimeHandle};
#[cfg(feature = "native")]
use turul_rt_native as backend;
#[cfg(not(feature = "native"))]
use turul_rt_tokio as backend;

#[cfg(feature = "native")]
const BACKEND: &str = "native";
#[cfg(not(feature = "native"))]
const BACKEND: &str = "tokio";

const WARM_UP: Duration = Duration::from_secs(2);
const HANDLER_WAIT: Duration = Duration::from_millis(5);

fn percentile(sorted: &[u64], fraction: f64) -> u64 {
    let index = ((sorted.len() as f64 - 1.0) * fraction).round() as usize;
    sorted[index]
}

async fn client_loop(
    runtime: RuntimeHandle,
    addr: std::net::SocketAddr,
    until: turul_rt::Instant,
    measured_from: turul_rt::Instant,
    delay: Duration,
) -> (Vec<u64>, u64) {
    runtime.sleep_until(runtime.now() + delay).await;
    let client = Client::new(Connector, &runtime, ClientConfig::default());
    let uri: Uri = format!("http://{addr}/").parse().expect("a valid uri");
    let (mut micros, mut errors) = (Vec::new(), 0);
    while runtime.now() < until {
        let began = runtime.now();
        let request = Request::builder()
            .uri(uri.clone())
            .body(Body::empty())
            .expect("a valid request");
        let answered = match client.send(request, SendOptions::default()).await {
            Ok(response) => response.into_body().collect(1024).await.is_ok(),
            Err(error) => {
                eprintln!(
                    "request failed after {:?}: {error}",
                    runtime.now().duration_since(began)
                );
                false
            }
        };
        if !answered {
            errors += 1;
        } else if began >= measured_from {
            micros.push(runtime.now().duration_since(began).as_micros() as u64);
        }
    }
    (micros, errors)
}

fn requests(seconds: u64, active: usize, ramp_ms: u64) -> Result<(), Box<dyn std::error::Error>> {
    let runtime = backend::Runtime::multi_thread(4)?;
    let handle = runtime.handle();
    let (micros, errors) = runtime.block_on(async {
        let listener = backend::net::TcpListener::bind(([127, 0, 0, 1], 0).into()).await?;
        let waiting = handle.clone();
        let service = move |_: Request<Body>, _: RequestContext| {
            let runtime = waiting.clone();
            async move {
                runtime.sleep_until(runtime.now() + HANDLER_WAIT).await;
                Response::new(Body::from("ok"))
            }
        };
        let config = Config {
            max_connections: None,
            ..Config::default()
        };
        let server = Server::bind(listener, service, config, &handle)?;
        let started = handle.now();
        let until = started + Duration::from_secs(seconds);
        let measured_from = started + WARM_UP;
        let clients: Vec<_> = (0..active)
            .map(|index| {
                let delay =
                    Duration::from_micros(ramp_ms * 1000 * index as u64 / active.max(1) as u64);
                handle.spawn(client_loop(
                    handle.clone(),
                    server.local_addr(),
                    until,
                    measured_from,
                    delay,
                ))
            })
            .collect();
        let (mut micros, mut errors) = (Vec::new(), 0);
        for client in clients {
            let (mut part, failed) = client.await.expect("a client ran");
            micros.append(&mut part);
            errors += failed;
        }
        server.shutdown(Duration::from_secs(5)).await;
        Ok::<_, std::io::Error>((micros, errors))
    })?;
    let mut sorted = micros;
    sorted.sort_unstable();
    let measured = seconds.saturating_sub(WARM_UP.as_secs()).max(1);
    println!(
        "{BACKEND}\trequests\t{active}\t{}\t{}\t{}\t{}\t{}\terrors={errors}",
        sorted.len(),
        sorted.len() as u64 / measured,
        percentile(&sorted, 0.5),
        percentile(&sorted, 0.99),
        sorted.last().copied().unwrap_or(0)
    );
    Ok(())
}

fn token(seconds: u64, live: usize) -> Result<(), Box<dyn std::error::Error>> {
    let runtime = backend::Runtime::multi_thread(4)?;
    let handle = runtime.handle();
    let (calls, elapsed) = runtime.block_on(async {
        let parent = CancellationToken::new();
        let _alive: Vec<_> = (0..live).map(|_| parent.child_token()).collect();
        let started = handle.now();
        let until = started + Duration::from_secs(seconds);
        let tasks: Vec<_> = (0..4)
            .map(|_| {
                let parent = parent.clone();
                let runtime = handle.clone();
                handle.spawn(async move {
                    let mut calls = 0u64;
                    while runtime.now() < until {
                        for _ in 0..256 {
                            drop(parent.child_token());
                        }
                        calls += 256;
                    }
                    calls
                })
            })
            .collect();
        let mut calls = 0;
        for task in tasks {
            calls += task.await.expect("a task ran");
        }
        (calls, handle.now().duration_since(started))
    });
    println!(
        "{BACKEND}\ttoken\t{live}\t{calls}\t{}",
        (elapsed.as_nanos() as u64 * 4) / calls.max(1)
    );
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [mode, seconds, count, rest @ ..] = args.as_slice() else {
        return Err("usage: turul-rt-concurrency requests|token SECONDS COUNT [RAMP_MS]".into());
    };
    let (seconds, count): (u64, usize) = (seconds.parse()?, count.parse()?);
    let ramp_ms: u64 = rest.first().map_or(Ok(0), |ramp| ramp.parse())?;
    match mode.as_str() {
        "requests" => requests(seconds, count, ramp_ms),
        "token" => token(seconds, count),
        _ => Err("the mode is requests or token".into()),
    }
}
