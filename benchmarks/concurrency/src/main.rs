//! Three modes, each printing tab-separated lines.
//!
//! `serve SECONDS [WORKERS]` runs a server on a loopback port for SECONDS (or until its input has a line or ends), prints `listening ADDR` as soon as it is
//! ready and `served=N` when it ends. It has no connection cap, so the cap is not part of what a run measures.
//!
//! `load ADDR WORKLOAD SECONDS ACTIVE [RAMP_MS [WORKERS]]` runs ACTIVE clients against a server, from another process
//! and possibly another backend, and prints the backend, the workload, ACTIVE, the operations measured, per second,
//! the median, 99th percentile and largest latency, the same three for each client's first request (which includes
//! its connect), the events and their median and 99th-percentile lateness, the cancelled requests, the failures in the
//! first two seconds and after, their classes, and the handlers left on the server. The workloads are `immediate`,
//! `once` (one request for each client and no more), `fresh` (a new connection for every request), `timer`, `json`, `cpu`, `fanout`, `events` and `mixed`.
//!
//! `inproc SECONDS WORKLOAD ACTIVE [RAMP_MS [WORKERS [split]]]` serves and loads on one runtime in one process, with no cap.
//!
//! `serve-with-load SECONDS WORKERS TARGET WORKLOAD ACTIVE` serves, and on the same runtime loads the server at TARGET.
//!
//! `serve SECONDS WORKERS nodeadlines` also leaves out the request and header-read timeouts (two timers a request).
//!
//! `timers SECONDS TASKS together|random` runs TASKS tasks that only sleep, with no HTTP: the sleeps completed and per
//! second, and how late they woke (median, 99th percentile, largest, microseconds). `together` puts every expiry on
//! one instant, `random` spreads them.
//!
//! `pool SECONDS AUTHORITIES ACTIVE` has one client with one pool send requests to AUTHORITIES servers in turn, from ACTIVE
//! tasks, and prints the requests, per second, the median and 99th-percentile latency, the idle connections the pool held at
//! the end, and the failures.
//!
//! `token SECONDS LIVE` makes four tasks create and drop child tokens of one parent that already has LIVE children, and
//! prints the nanoseconds one task spends per call.
//!
//! `cargo run --release -p turul-rt-concurrency -- load 127.0.0.1:8080 immediate 20 500` (tokio) or with
//! `--no-default-features --features native`.

use std::io::Write;
use std::time::Duration;

use turul_rt::{CancellationToken, RuntimeHandle};
use turul_rt_concurrency::{
    BACKEND, Expiry, Fault, Runtime, Workload, drive, percentile, pool_study, start, timer_only,
};

type Failed = Box<dyn std::error::Error>;

/// Waits for SECONDS or for the process's input to have a line or end, so that a script can ask for the statistics.
async fn wait_for_stop(handle: &RuntimeHandle, seconds: u64) {
    let stop = CancellationToken::new();
    let input = stop.clone();
    // A blocking read of standard input, which no runtime task can do.
    #[allow(clippy::disallowed_methods)]
    let reader = std::thread::spawn(move || {
        let mut line = String::new();
        let _ = std::io::stdin().read_line(&mut line);
        input.cancel();
    });
    drop(reader);
    let until = handle.now() + Duration::from_secs(seconds);
    while handle.now() < until && !stop.is_cancelled() {
        handle
            .sleep_until(handle.now() + Duration::from_millis(20))
            .await;
    }
}

fn serve(seconds: u64, workers: usize, deadlines: bool) -> Result<(), Failed> {
    let runtime = Runtime::multi_thread(workers)?;
    let handle = runtime.handle();
    runtime.block_on(async {
        let (server, stats) = start(&handle, Fault::None, deadlines).await?;
        println!("listening {}", server.local_addr());
        std::io::stdout().flush()?;
        wait_for_stop(&handle, seconds).await;
        server.shutdown(Duration::from_secs(5)).await;
        println!("served={}", stats.served());
        Ok::<_, Failed>(())
    })
}

/// `serve-with-load SECONDS WORKERS TARGET WORKLOAD ACTIVE`: a server and, on the same runtime, ACTIVE clients of
/// WORKLOAD sending to the server at TARGET (another process) for SECONDS. It is the shape of a service that takes
/// inbound requests while making outbound ones. It prints `listening ADDR`, ends on a line of input or after SECONDS
/// plus the load's own time, then prints the outbound load's row and the server's statistics.
fn serve_with_load(args: &[String]) -> Result<(), Failed> {
    let [seconds, workers, target, workload, active] = args else {
        return Err("usage: serve-with-load SECONDS WORKERS TARGET WORKLOAD ACTIVE".into());
    };
    let (seconds, workers, active): (u64, usize, usize) =
        (seconds.parse()?, workers.parse()?, active.parse()?);
    let workload = Workload::parse(workload).ok_or("an unknown workload")?;
    let runtime = Runtime::multi_thread(workers)?;
    let handle = runtime.handle();
    let target = target.parse()?;
    runtime.block_on(async {
        let (server, stats) = start(&handle, Fault::None, true).await?;
        println!("listening {}", server.local_addr());
        std::io::stdout().flush()?;
        let outbound = handle.spawn(drive(
            handle.clone(),
            target,
            workload,
            active,
            seconds,
            Duration::from_secs(2),
            Duration::ZERO,
        ));
        wait_for_stop(&handle, seconds + 30).await;
        if let Ok(report) = outbound.await {
            print_report(workload, active, &report);
        }
        server.shutdown(Duration::from_secs(5)).await;
        println!("served={}", stats.served());
        Ok::<_, Failed>(())
    })
}

fn load(args: &[String]) -> Result<(), Failed> {
    let [addr, workload, seconds, active, rest @ ..] = args else {
        return Err("usage: load ADDR WORKLOAD SECONDS ACTIVE [RAMP_MS [WORKERS]]".into());
    };
    let workload = Workload::parse(workload).ok_or(
        "the workload is immediate, once, fresh, timer, json, cpu, fanout, events or mixed",
    )?;
    let (seconds, active): (u64, usize) = (seconds.parse()?, active.parse()?);
    let ramp: u64 = rest.first().map_or(Ok(0), |ramp| ramp.parse())?;
    let workers: usize = rest.get(1).map_or(Ok(8), |workers| workers.parse())?;
    let runtime = Runtime::multi_thread(workers)?;
    let handle = runtime.handle();
    let addr = addr.parse()?;
    let report = runtime.block_on(drive(
        handle,
        addr,
        workload,
        active,
        seconds,
        Duration::from_secs(2),
        Duration::from_millis(ramp),
    ));
    print_report(workload, active, &report);
    Ok(())
}

/// `inproc SECONDS WORKLOAD ACTIVE [RAMP_MS [WORKERS [split]]]`: the server and the clients on one runtime, as a single process
/// serving and loading itself, with no connection cap.
fn in_process(args: &[String]) -> Result<(), Failed> {
    let [seconds, workload, active, rest @ ..] = args else {
        return Err("usage: inproc SECONDS WORKLOAD ACTIVE [RAMP_MS [WORKERS]]".into());
    };
    let workload = Workload::parse(workload).ok_or("an unknown workload")?;
    let (seconds, active): (u64, usize) = (seconds.parse()?, active.parse()?);
    let ramp: u64 = rest.first().map_or(Ok(0), |ramp| ramp.parse())?;
    let workers: usize = rest.get(1).map_or(Ok(4), |workers| workers.parse())?;
    let runtime = Runtime::multi_thread(workers)?;
    let handle = runtime.handle();
    // With `split` the server has a runtime of its own in the same process, so only the scheduler is shared out.
    let split = rest.get(2).is_some_and(|word| word == "split");
    let server_runtime = if split {
        Some(Runtime::multi_thread(workers)?)
    } else {
        None
    };
    let own_server = match &server_runtime {
        Some(own) => {
            let own_handle = own.handle();
            Some(own.block_on(start(&own_handle, Fault::None, true))?)
        }
        None => None,
    };
    let report = runtime.block_on(async {
        let (server, _stats) = match own_server {
            Some(started) => started,
            None => start(&handle, Fault::None, true).await?,
        };
        let report = drive(
            handle.clone(),
            server.local_addr(),
            workload,
            active,
            seconds,
            Duration::from_secs(2),
            Duration::from_millis(ramp),
        )
        .await;
        server.shutdown(Duration::from_secs(5)).await;
        Ok::<_, Failed>(report)
    })?;
    print_report(workload, active, &report);
    Ok(())
}

/// `inproc-threads ACTIVE [WORKERS]`: the server on this process's runtime, and the clients plain operating-system
/// threads released together, each making one request with `std::net`. The clients use no runtime, so on the native
/// backend they leave its single reactor to the server.
fn in_process_threads(args: &[String]) -> Result<(), Failed> {
    use std::io::{Read, Write};
    use std::sync::{Barrier, Mutex, PoisonError};
    let [active, rest @ ..] = args else {
        return Err("usage: inproc-threads ACTIVE [WORKERS]".into());
    };
    let active: usize = active.parse()?;
    let workers: usize = rest.first().map_or(Ok(4), |workers| workers.parse())?;
    let runtime = Runtime::multi_thread(workers)?;
    let handle = runtime.handle();
    let (server, _stats) = runtime.block_on(start(&handle, Fault::None, true))?;
    let addr = server.local_addr();
    let release = Barrier::new(active);
    let failures = Mutex::new(std::collections::BTreeMap::<String, u64>::new());
    std::thread::scope(|scope| {
        let clients: Vec<_> = (0..active)
            .map(|_| {
                scope.spawn(|| {
                    release.wait();
                    let fail = |stage: &str, error: &std::io::Error| {
                        *failures
                            .lock()
                            .unwrap_or_else(PoisonError::into_inner)
                            .entry(format!(
                                "{stage} {:?}/os{:?}",
                                error.kind(),
                                error.raw_os_error()
                            ))
                            .or_default() += 1;
                    };
                    let mut stream = match std::net::TcpStream::connect(addr) {
                        Ok(stream) => stream,
                        Err(error) => return fail("connect", &error),
                    };
                    if let Err(error) =
                        stream.write_all(b"GET /immediate HTTP/1.1\r\nHost: control\r\n\r\n")
                    {
                        return fail("write", &error);
                    }
                    let mut received = Vec::new();
                    let mut chunk = [0u8; 2048];
                    while !received.ends_with(b"ok") {
                        match stream.read(&mut chunk) {
                            Ok(0) => {
                                return fail(
                                    "closed",
                                    &std::io::Error::other("closed without a response"),
                                );
                            }
                            Ok(n) => received.extend_from_slice(&chunk[..n]),
                            Err(error) => return fail("read", &error),
                        }
                    }
                })
            })
            .collect();
        for client in clients {
            let _ = client.join();
        }
    });
    let failures = failures
        .into_inner()
        .unwrap_or_else(PoisonError::into_inner);
    let failed: u64 = failures.values().sum();
    let ok = active as u64 - failed;
    let classes = failures
        .iter()
        .map(|(what, count)| format!("{what}={count}"))
        .collect::<Vec<_>>()
        .join(";");
    println!(
        "{BACKEND}\tinproc-threads\t{active}\tok={ok}\tfailed={failed}\t{}",
        if classes.is_empty() { "-" } else { &classes }
    );
    runtime.block_on(server.shutdown(Duration::from_secs(5)));
    Ok(())
}

fn print_report(workload: Workload, active: usize, report: &turul_rt_concurrency::Report) {
    let classes = report
        .classes
        .iter()
        .map(|(class, count)| format!("{class}={count}"))
        .collect::<Vec<_>>()
        .join(";");
    println!(
        "{BACKEND}\t{workload:?}\t{active}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
        report.operations,
        report.per_second,
        percentile(&report.micros, 0.5),
        percentile(&report.micros, 0.99),
        report.micros.last().copied().unwrap_or(0),
        percentile(&report.first, 0.5),
        percentile(&report.first, 0.99),
        report.first.last().copied().unwrap_or(0),
        report.events,
        percentile(&report.lateness, 0.5),
        percentile(&report.lateness, 0.99),
        report.cancelled,
        report.early_failures,
        report.late_failures,
        if classes.is_empty() { "-" } else { &classes },
        report
            .server_live_after
            .map_or_else(|| "unknown".to_owned(), |live| live.to_string()),
    );
    for detail in &report.first_details {
        eprintln!("failure: {detail}");
    }
}

fn timers(seconds: u64, tasks: usize, expiry: &str) -> Result<(), Failed> {
    let expiry = match expiry {
        "together" => Expiry::Together,
        "random" => Expiry::Random,
        _ => return Err("the expiry is together or random".into()),
    };
    let runtime = Runtime::multi_thread(4)?;
    let handle = runtime.handle();
    let report = runtime.block_on(timer_only(handle, tasks, seconds, expiry));
    println!(
        "{BACKEND}\ttimers\t{tasks}\t{expiry:?}\t{}\t{}\t{}\t{}\t{}",
        report.sleeps, report.per_second, report.late_p50, report.late_p99, report.late_max
    );
    Ok(())
}

fn pool(seconds: u64, authorities: usize, active: usize) -> Result<(), Failed> {
    let runtime = Runtime::multi_thread(8)?;
    let handle = runtime.handle();
    let report = runtime.block_on(pool_study(handle, authorities, active, seconds));
    println!(
        "{BACKEND}\tpool\t{authorities}\t{active}\t{}\t{}\t{}\t{}\t{}\tfailures={}",
        report.requests,
        report.per_second,
        report.p50,
        report.p99,
        report.idle_at_end,
        report.failures
    );
    Ok(())
}

fn token(seconds: u64, live: usize) -> Result<(), Failed> {
    let runtime = Runtime::multi_thread(4)?;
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

fn main() -> Result<(), Failed> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [mode, seconds, rest @ ..] if mode == "serve" => serve(
            seconds.parse()?,
            rest.first().map_or(Ok(4), |workers| workers.parse())?,
            rest.get(1).is_none_or(|deadlines| deadlines != "nodeadlines"),
        ),
        [mode, seconds, authorities, active] if mode == "pool" => pool(seconds.parse()?, authorities.parse()?, active.parse()?),
        [mode, seconds, tasks, expiry] if mode == "timers" => timers(seconds.parse()?, tasks.parse()?, expiry),
        [mode, rest @ ..] if mode == "load" => load(rest),
        [mode, rest @ ..] if mode == "inproc" => in_process(rest),
        [mode, rest @ ..] if mode == "serve-with-load" => serve_with_load(rest),
        [mode, rest @ ..] if mode == "inproc-threads" => in_process_threads(rest),
        [mode, seconds, live] if mode == "token" => token(seconds.parse()?, live.parse()?),
        _ => Err("usage: serve SECONDS [WORKERS [nodeadlines]] | timers SECONDS TASKS together|random | load ADDR WORKLOAD SECONDS ACTIVE [RAMP_MS [WORKERS]] | inproc SECONDS WORKLOAD ACTIVE [RAMP_MS [WORKERS]] | token SECONDS LIVE".into()),
    }
}
