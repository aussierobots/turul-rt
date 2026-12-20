//! Runs one conformance workload through the turul-rt contract on the tokio backend (or the native backend, built with
//! the `native` feature), in one scheduler flavour, and
//! prints one TSV line per sample: `workload<TAB>flavour<TAB>unit<TAB>value`.
//! Usage: turul-rt-contract-harness <workload> <mt|ct> <workers>
//!
//! The batch sizes, warm-up counts, units and output format must stay identical to the plain-tokio harness's, so one
//! analysis serves both.

#![forbid(unsafe_code)]
// This crate measures the runtime from outside and is not runtime code, so it reads the wall clock directly.
#![allow(clippy::disallowed_methods)]

use std::time::{Duration, Instant};

use turul_rt::{CancellationToken, RuntimeHandle, conformance};
#[cfg(feature = "native")]
use turul_rt_native::Runtime;
#[cfg(not(feature = "native"))]
use turul_rt_tokio::Runtime;

fn runtime(flavour: &str, workers: usize) -> Runtime {
    match flavour {
        "mt" => Runtime::multi_thread(workers).expect("multi-thread runtime builds"),
        "ct" => Runtime::current_thread().expect("current-thread runtime builds"),
        other => panic!("unknown flavour {other}"),
    }
}

fn emit(workload: &str, flavour: &str, unit: &str, value: f64) {
    println!("{workload}\t{flavour}\t{unit}\t{value}");
}

fn resident_kib() -> u64 {
    let out = std::process::Command::new("ps")
        .args(["-o", "rss=", "-p", &std::process::id().to_string()])
        .output()
        .expect("ps runs");
    String::from_utf8_lossy(&out.stdout)
        .trim()
        .parse()
        .unwrap_or(0)
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let (workload, flavour) = (args[1].as_str(), args[2].as_str());
    let workers: usize = args
        .get(3)
        .map_or(6, |w| w.parse().expect("workers is a number"));

    if workload == "runtime_init" {
        for _ in 0..20 {
            drop(runtime(flavour, workers));
        }
        for _ in 0..200 {
            let start = Instant::now();
            let built = runtime(flavour, workers);
            emit(workload, flavour, "us", start.elapsed().as_secs_f64() * 1e6);
            drop(built);
        }
        return;
    }

    #[cfg(feature = "native")]
    if workload == "direct_spawn_join" {
        direct_spawn_join(flavour, workers);
        return;
    }

    let runtime = runtime(flavour, workers);
    let handle = runtime.handle();
    runtime.block_on(run(workload, flavour, &handle));
}

/// `spawn_join` on `async-executor` used directly, with worker threads that run it and the main thread joining, and
/// none of the turul-rt layer: the floor the native backend's spawn cost is measured against. Workers are left to the
/// end of the process.
#[cfg(feature = "native")]
fn direct_spawn_join(flavour: &str, workers: usize) {
    const TASKS: usize = 1000;
    let executor = std::sync::Arc::new(async_executor::Executor::new());
    assert_eq!(
        flavour, "mt",
        "the direct executor is measured with workers only"
    );
    for _ in 0..workers {
        let executor = std::sync::Arc::clone(&executor);
        std::thread::spawn(move || {
            async_io::block_on(executor.run(std::future::pending::<()>()));
        });
    }
    let round = || async {
        let handles: Vec<_> = (0..TASKS)
            .map(|i| executor.spawn(async move { i }))
            .collect();
        for (i, task) in handles.into_iter().enumerate() {
            assert_eq!(task.await, i);
        }
    };
    async_io::block_on(async {
        for _ in 0..20 {
            round().await;
        }
        for _ in 0..200 {
            let start = Instant::now();
            round().await;
            emit(
                "direct_spawn_join",
                flavour,
                "ns_per_task",
                start.elapsed().as_secs_f64() * 1e9 / TASKS as f64,
            );
        }
    });
}

async fn run(workload: &str, flavour: &str, handle: &RuntimeHandle) {
    match workload {
        "spawn_join" => {
            const TASKS: usize = 1000;
            for _ in 0..20 {
                conformance::spawn_join(handle, TASKS).await;
            }
            for _ in 0..200 {
                let start = Instant::now();
                conformance::spawn_join(handle, TASKS).await;
                emit(
                    workload,
                    flavour,
                    "ns_per_task",
                    start.elapsed().as_secs_f64() * 1e9 / TASKS as f64,
                );
            }
        }
        "wake_pingpong" => {
            const ROUND_TRIPS: u64 = 5000;
            for round in 0..200 {
                let start = Instant::now();
                conformance::pingpong(handle, ROUND_TRIPS).await;
                if round >= 20 {
                    emit(
                        workload,
                        flavour,
                        "ns_per_roundtrip",
                        start.elapsed().as_secs_f64() * 1e9 / ROUND_TRIPS as f64,
                    );
                }
            }
        }
        "mpsc_throughput" => {
            const MESSAGES: u64 = 1_000_000;
            for round in 0..30 {
                let start = Instant::now();
                conformance::mpsc_transfer(handle, MESSAGES, 1024).await;
                if round >= 5 {
                    emit(
                        workload,
                        flavour,
                        "msgs_per_s",
                        MESSAGES as f64 / start.elapsed().as_secs_f64(),
                    );
                }
            }
        }
        "timer_accuracy" => {
            for _ in 0..50 {
                conformance::sleep_lateness(handle, Duration::from_millis(1)).await;
            }
            for _ in 0..2000 {
                let late = conformance::sleep_lateness(handle, Duration::from_millis(1)).await;
                emit(workload, flavour, "ms_late", late.as_secs_f64() * 1e3);
            }
        }
        "cancel_latency" => {
            for _ in 0..200 {
                let latency =
                    conformance::cancel_to_observe(handle, Duration::from_micros(200)).await;
                emit(
                    workload,
                    flavour,
                    "us_to_observe",
                    latency.as_secs_f64() * 1e6,
                );
            }
        }
        "idle_memory" => idle_memory(flavour, handle).await,
        other => panic!("unknown workload {other}"),
    }
}

/// Resident memory added by parked tasks, per task. One measured pass per process: after the first pass the allocator
/// reuses retained pages, so later passes read close to zero growth. Tasks park on a cancellation token.
async fn idle_memory(flavour: &str, handle: &RuntimeHandle) {
    const TASKS: usize = 10_000;
    let gate = CancellationToken::new();
    let before = resident_kib();
    let parked: Vec<_> = (0..TASKS)
        .map(|_| {
            let gate = gate.clone();
            handle.spawn(async move { gate.cancelled().await })
        })
        .collect();
    conformance::sleep_lateness(handle, Duration::from_millis(100)).await;
    let after = resident_kib();
    let per_task = after.saturating_sub(before) as f64 * 1024.0 / TASKS as f64;
    emit("idle_memory", flavour, "bytes_per_idle_task", per_task);
    gate.cancel();
    for task in parked {
        task.await.expect("parked task finishes");
    }
}
