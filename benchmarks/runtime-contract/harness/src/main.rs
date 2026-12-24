//! Runs one conformance workload through the turul-rt-core contract on the tokio backend (or the native backend, built with
//! the `native` feature), in one scheduler flavour, and
//! prints one TSV line per sample: `workload<TAB>flavour<TAB>unit<TAB>value`.
//! Usage: turul-rt-contract-harness <workload> <mt|ct> <workers>
//!
//! The batch sizes, warm-up counts, units and output format must stay identical to the plain-tokio harness's, so one
//! analysis serves both.

#![forbid(unsafe_code)]
// This crate measures the runtime from outside and is not runtime code, so it reads the wall clock directly.
#![allow(clippy::disallowed_methods)]

#[cfg(feature = "native")]
mod cost;
mod load;
mod messages;
mod rpc;
mod sched;
mod serve;
mod sites;
mod skew;

use std::time::{Duration, Instant};

use turul_rt_core::{CancellationToken, RuntimeHandle, conformance};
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

/// The threads of this process, the calling one included (Linux and macOS).
fn threads() -> usize {
    if let Ok(status) = std::fs::read_to_string("/proc/self/status") {
        return status
            .lines()
            .find_map(|line| line.strip_prefix("Threads:"))
            .and_then(|count| count.trim().parse().ok())
            .unwrap_or(0);
    }
    let out = std::process::Command::new("ps")
        .args(["-M", "-p", &std::process::id().to_string()])
        .output()
        .expect("ps runs");
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .count()
        .saturating_sub(1)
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

    // What is left behind by runtimes that have been made and dropped.
    if workload == "reclaim" {
        for round in 1..=1000 {
            let built = runtime(flavour, workers);
            built.block_on(async {});
            drop(built);
            if [1, 10, 100, 1000].contains(&round) {
                emit(
                    workload,
                    flavour,
                    &format!("threads_after_{round}"),
                    threads() as f64,
                );
                emit(
                    workload,
                    flavour,
                    &format!("kib_after_{round}"),
                    resident_kib() as f64,
                );
            }
        }
        return;
    }

    if let Some(rest) = workload.strip_prefix("sched/") {
        assert!(
            sched::run(rest, flavour, workers),
            "unknown scheduler workload {workload}"
        );
        return;
    }
    if let Some(rest) = workload.strip_prefix("skew/") {
        assert!(
            sched::skew(rest, flavour, workers),
            "unknown skew workload {workload}"
        );
        return;
    }

    if let Some(rest) = workload.strip_prefix("load/") {
        assert!(load::run(rest), "unknown load workload {workload}");
        return;
    }
    #[cfg(feature = "native")]
    if workload == "cost" {
        let runtime = runtime(flavour, workers);
        let handle = runtime.handle();
        runtime.block_on(async { cost::run(&handle, block_counter()) });
        return;
    }
    if let Some(rest) = workload.strip_prefix("closed/") {
        assert!(
            sched::closed(rest, flavour, workers),
            "unknown load workload {workload}"
        );
        return;
    }
    if let Some(series) = workload.strip_prefix("serve/") {
        assert!(
            sched::serve(series, flavour, workers),
            "unknown server series {series}"
        );
        return;
    }

    if let Some(rest) = workload.strip_prefix("msg/") {
        assert!(
            sched::messages(rest, flavour, workers),
            "unknown message workload {workload}"
        );
        return;
    }

    if let Some(rest) = workload.strip_prefix("rpc/") {
        assert!(
            sched::rpc(rest, flavour, workers, block_counter()),
            "unknown RPC workload {workload}"
        );
        return;
    }

    if let Some(rest) = workload.strip_prefix("lifecycle/") {
        assert!(
            sched::lifecycle(rest, flavour),
            "unknown lifecycle workload {workload}"
        );
        return;
    }

    let runtime = runtime(flavour, workers);
    let handle = runtime.handle();
    runtime.block_on(run(workload, flavour, &handle));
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
        // The caller reads what the process used over these three: nothing to do, one small task every 5 ms, and many
        // short timers that all fire.
        "idle" => {
            conformance::sleep_lateness(handle, Duration::from_secs(5)).await;
        }
        "sparse" => {
            for _ in 0..1_000 {
                conformance::sleep_lateness(handle, Duration::from_millis(5)).await;
                handle.spawn(async {}).await.expect("the task runs");
            }
        }
        "timers" => {
            let sleepers: Vec<_> = (0..TIMER_TASKS)
                .map(|task| {
                    let own = handle.clone();
                    handle.spawn(async move {
                        for round in 0..TIMERS_PER_TASK {
                            let ms = 1 + (task + round) % 10;
                            conformance::sleep_lateness(&own, Duration::from_millis(ms)).await;
                        }
                    })
                })
                .collect();
            for sleeper in sleepers {
                sleeper.await.expect("the task sleeps");
            }
        }
        other => panic!("unknown workload {other}"),
    }
}

const TIMER_TASKS: u64 = 200;
const TIMERS_PER_TASK: u64 = 100;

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
