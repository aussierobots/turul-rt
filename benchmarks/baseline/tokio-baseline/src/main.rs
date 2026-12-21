//! Microbenchmarks on tokio. One process runs one workload in one scheduler flavour and
//! prints one TSV line per sample: `workload<TAB>flavour<TAB>unit<TAB>value`.
//! Usage: tokio-baseline <workload> <mt|ct> <workers>
#![forbid(unsafe_code)]
#[path = "../../../runtime-contract/harness/src/messages.rs"]
mod messages;
#[path = "../../../runtime-contract/harness/src/rpc.rs"]
mod rpc;
#[path = "../../../runtime-contract/harness/src/serve.rs"]
mod serve;
#[path = "../../../runtime-contract/harness/src/sites.rs"]
mod sites;
#[path = "../../../runtime-contract/harness/src/skew.rs"]
mod skew;
mod tokio_sched;

use std::time::{Duration, Instant};
use tokio::runtime::{Builder, Runtime};
use tokio::sync::{Notify, broadcast, mpsc};
use tokio_util::sync::CancellationToken;

fn runtime(flavour: &str, workers: usize) -> Runtime {
    match flavour {
        "mt" => Builder::new_multi_thread()
            .worker_threads(workers)
            .enable_all()
            .build()
            .unwrap(),
        "ct" => Builder::new_current_thread().enable_all().build().unwrap(),
        other => panic!("unknown flavour {other}"),
    }
}

fn emit(workload: &str, flavour: &str, unit: &str, value: f64) {
    println!("{workload}\t{flavour}\t{unit}\t{value}");
}

/// Counts every heap block, for the runs that report allocations and no times.
#[cfg(feature = "count-allocations")]
#[global_allocator]
static ALLOCATOR: dhat::Alloc = dhat::Alloc;

#[cfg(feature = "count-allocations")]
fn block_counter() -> Option<fn() -> u64> {
    // Kept for the life of the process: the counts are read while it is alive.
    std::mem::forget(dhat::Profiler::builder().testing().build());
    Some(|| dhat::HeapStats::get().total_blocks)
}

#[cfg(not(feature = "count-allocations"))]
fn block_counter() -> Option<fn() -> u64> {
    None
}

fn rss_kib() -> u64 {
    let out = std::process::Command::new("ps")
        .args(["-o", "rss=", "-p", &std::process::id().to_string()])
        .output()
        .expect("ps");
    String::from_utf8_lossy(&out.stdout)
        .trim()
        .parse()
        .unwrap_or(0)
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let (workload, flavour) = (args[1].as_str(), args[2].as_str());
    let workers: usize = args.get(3).map(|w| w.parse().unwrap()).unwrap_or(6);
    let f = flavour;

    if let Some(rest) = workload.strip_prefix("sched/") {
        assert!(
            tokio_sched::run(rest, f, &runtime(f, workers)),
            "unknown scheduler workload {workload}"
        );
        return;
    }
    if let Some(rest) = workload.strip_prefix("skew/") {
        assert!(
            tokio_sched::skew(rest, f, workers),
            "unknown skew workload {workload}"
        );
        return;
    }
    if let Some(series) = workload.strip_prefix("serve/") {
        assert!(
            tokio_sched::serve(series, workers),
            "unknown server series {series}"
        );
        return;
    }
    if let Some(rest) = workload.strip_prefix("msg/") {
        let runtime = runtime(f, workers);
        assert!(
            tokio_sched::messages(rest, f, &runtime),
            "unknown message workload {workload}"
        );
        return;
    }
    if let Some(rest) = workload.strip_prefix("rpc/") {
        let runtime = runtime(f, workers);
        assert!(
            tokio_sched::rpc(rest, f, workers, &runtime, block_counter()),
            "unknown RPC workload {workload}"
        );
        return;
    }

    match workload {
        // Runtime init: wall time to build a runtime, per build.
        "runtime_init" => {
            for _ in 0..20 {
                drop(runtime(f, workers));
            } // warm-up
            for _ in 0..200 {
                let t = Instant::now();
                let rt = runtime(f, workers);
                emit(workload, f, "us", t.elapsed().as_secs_f64() * 1e6);
                drop(rt);
            }
        }
        // Spawn and join: per spawned trivial task, batches of 1000.
        "spawn_join" => {
            let rt = runtime(f, workers);
            rt.block_on(async {
                for _ in 0..20 {
                    run_spawn_batch(1000).await;
                } // warm-up
                for _ in 0..200 {
                    let t = Instant::now();
                    run_spawn_batch(1000).await;
                    emit(
                        workload,
                        f,
                        "ns_per_task",
                        t.elapsed().as_secs_f64() * 1e9 / 1000.0,
                    );
                }
            });
        }
        // Wake: ping-pong between two tasks over a bounded channel of capacity 1.
        "wake_pingpong" => {
            let rt = runtime(f, workers);
            rt.block_on(async {
                let (a_tx, mut a_rx) = mpsc::channel::<u64>(1);
                let (b_tx, mut b_rx) = mpsc::channel::<u64>(1);
                let echo = tokio::spawn(async move {
                    while let Some(v) = b_rx.recv().await {
                        if a_tx.send(v).await.is_err() {
                            break;
                        }
                    }
                });
                for round in 0..200 {
                    let n = 5000u64;
                    let t = Instant::now();
                    for i in 0..n {
                        b_tx.send(i).await.unwrap();
                        assert_eq!(a_rx.recv().await.unwrap(), i);
                    }
                    if round >= 20 {
                        emit(
                            workload,
                            f,
                            "ns_per_roundtrip",
                            t.elapsed().as_secs_f64() * 1e9 / n as f64,
                        );
                    }
                }
                drop(b_tx);
                echo.await.unwrap();
            });
        }
        // Channel throughput: one producer task, one consumer, bounded capacity 1024.
        "mpsc_throughput" => {
            let rt = runtime(f, workers);
            rt.block_on(async {
                for round in 0..30 {
                    let n = 1_000_000u64;
                    let (tx, mut rx) = mpsc::channel::<u64>(1024);
                    let t = Instant::now();
                    let p = tokio::spawn(async move {
                        for i in 0..n {
                            tx.send(i).await.unwrap();
                        }
                    });
                    let mut got = 0u64;
                    while rx.recv().await.is_some() {
                        got += 1;
                    }
                    p.await.unwrap();
                    assert_eq!(got, n);
                    if round >= 5 {
                        emit(
                            workload,
                            f,
                            "msgs_per_s",
                            n as f64 / t.elapsed().as_secs_f64(),
                        );
                    }
                }
            });
        }
        // Broadcast fan-out: one sender, 1000 receivers, 1000 messages; deliveries per second.
        "broadcast_fanout" => {
            let rt = runtime(f, workers);
            rt.block_on(async {
                for round in 0..20 {
                    let (tx, _) = broadcast::channel::<u64>(1024);
                    let receivers = 1000u64;
                    let msgs = 1000u64;
                    let mut handles = Vec::new();
                    for _ in 0..receivers {
                        let mut rx = tx.subscribe();
                        handles.push(tokio::spawn(async move {
                            let mut got = 0u64;
                            while rx.recv().await.is_ok() {
                                got += 1;
                            }
                            got
                        }));
                    }
                    let t = Instant::now();
                    for i in 0..msgs {
                        tx.send(i).unwrap();
                        tokio::task::yield_now().await;
                    }
                    drop(tx);
                    let mut delivered = 0u64;
                    for h in handles {
                        delivered += h.await.unwrap();
                    }
                    if round >= 3 {
                        emit(
                            workload,
                            f,
                            "deliveries_per_s",
                            delivered as f64 / t.elapsed().as_secs_f64(),
                        );
                    }
                }
            });
        }
        // Timer accuracy: lateness of 1 ms sleeps (actual minus requested), per sleep.
        "timer_accuracy" => {
            let rt = runtime(f, workers);
            rt.block_on(async {
                for _ in 0..50 {
                    tokio::time::sleep(Duration::from_millis(1)).await;
                }
                for _ in 0..2000 {
                    let t = Instant::now();
                    tokio::time::sleep(Duration::from_millis(1)).await;
                    let late = t.elapsed().as_secs_f64() * 1e3 - 1.0;
                    emit(workload, f, "ms_late", late);
                }
            });
        }
        // Cancellation: time from cancel() to the observing task completing.
        "cancel_latency" => {
            let rt = runtime(f, workers);
            rt.block_on(async {
                for _ in 0..200 {
                    let token = CancellationToken::new();
                    let child = token.clone();
                    let h = tokio::spawn(async move {
                        child.cancelled().await;
                    });
                    tokio::time::sleep(Duration::from_micros(200)).await; // let it park
                    let t = Instant::now();
                    token.cancel();
                    h.await.unwrap();
                    emit(
                        workload,
                        f,
                        "us_to_observe",
                        t.elapsed().as_secs_f64() * 1e6,
                    );
                }
            });
        }
        // Idle memory: RSS added by 10,000 parked tasks, per task.
        "idle_memory" => {
            let rt = runtime(f, workers);
            rt.block_on(async {
                // One measured pass per process: after the first pass the allocator reuses
                // retained pages, so later passes read ~0 RSS growth. Runs are separate processes.
                for _ in 0..1 {
                    let gate = std::sync::Arc::new(Notify::new());
                    let before = rss_kib();
                    let mut hs = Vec::with_capacity(10_000);
                    for _ in 0..10_000 {
                        let g = gate.clone();
                        hs.push(tokio::spawn(async move { g.notified().await }));
                    }
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    let after = rss_kib();
                    emit(
                        workload,
                        f,
                        "bytes_per_idle_task",
                        (after.saturating_sub(before)) as f64 * 1024.0 / 10_000.0,
                    );
                    gate.notify_waiters();
                    for h in hs {
                        h.await.unwrap();
                    }
                }
            });
        }
        other => panic!("unknown workload {other}"),
    }
}

async fn run_spawn_batch(n: usize) {
    let mut hs = Vec::with_capacity(n);
    for i in 0..n {
        hs.push(tokio::spawn(async move { i }));
    }
    for h in hs {
        h.await.unwrap();
    }
}
