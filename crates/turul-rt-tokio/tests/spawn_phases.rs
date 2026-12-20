//! Splits the cost of spawn-and-join on the multi-thread runtime into the time spent spawning and the time spent
//! joining, for plain tokio, for plain tokio carrying the contract's two extra allocations, and for the contract.
//! A measurement, not a check: run it with `benchmarks/runtime-contract/run_spawn_phases.sh`.
// This file measures the runtime from outside, so it reads the clock directly.
#![allow(clippy::disallowed_methods)]

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Instant;

use turul_rt_tokio::Runtime;

const BATCH: usize = 1000;
const WARM_UP: usize = 20;
const BATCHES: usize = 200;

/// A future that holds an allocation shared with the joiner and boxes its body, which is what the contract adds to a
/// tokio spawn.
struct Carrying {
    _shared: Arc<[u8; 120]>,
    body: Pin<Box<dyn Future<Output = usize> + Send>>,
}

impl Future for Carrying {
    type Output = usize;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<usize> {
        self.body.as_mut().poll(cx)
    }
}

fn median(mut values: Vec<f64>) -> f64 {
    values.sort_by(|a, b| a.total_cmp(b));
    values[values.len() / 2]
}

/// Runs batches of `BATCH` spawns, each followed by the joins, and returns the median per-task nanoseconds of the
/// spawning part and of the joining part.
fn measure<T, F>(
    spawn: impl Fn(usize) -> T,
    join: impl Fn(T) -> F,
    block_on: impl Fn(Pin<Box<dyn Future<Output = ()> + '_>>),
) -> (f64, f64)
where
    F: Future<Output = ()>,
{
    let mut spawning = Vec::new();
    let mut joining = Vec::new();
    block_on(Box::pin(async {
        for batch in 0..WARM_UP + BATCHES {
            let start = Instant::now();
            let tasks: Vec<T> = (0..BATCH).map(&spawn).collect();
            let spawned = Instant::now();
            for task in tasks {
                join(task).await;
            }
            if batch >= WARM_UP {
                spawning.push((spawned - start).as_secs_f64() * 1e9 / BATCH as f64);
                joining.push(spawned.elapsed().as_secs_f64() * 1e9 / BATCH as f64);
            }
        }
    }));
    (median(spawning), median(joining))
}

#[test]
#[ignore = "a measurement; run it with benchmarks/runtime-contract/run_spawn_phases.sh"]
fn spawn_and_join_phases() {
    println!("series\tspawn_ns_per_task\tjoin_ns_per_task");

    let tokio_runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(6)
        .enable_all()
        .build()
        .expect("tokio runtime builds");
    let (spawn, join) = measure(
        |i| tokio::spawn(async move { i }),
        |task| async move {
            task.await.expect("task completes");
        },
        |future| tokio_runtime.block_on(future),
    );
    println!("plain_tokio\t{spawn:.0}\t{join:.0}");

    let (spawn, join) = measure(
        |i| {
            let shared = Arc::new([0u8; 120]);
            let task = tokio::spawn(Carrying {
                _shared: Arc::clone(&shared),
                body: Box::pin(async move { i }),
            });
            (task, shared)
        },
        |(task, _shared)| async move {
            task.await.expect("task completes");
        },
        |future| tokio_runtime.block_on(future),
    );
    println!("plain_tokio_with_the_contracts_allocations\t{spawn:.0}\t{join:.0}");

    let runtime = Runtime::multi_thread(6).expect("runtime builds");
    let handle = runtime.handle();
    let (spawn, join) = measure(
        |i| handle.spawn(async move { i }),
        |task| async move {
            task.await.expect("task completes");
        },
        |future| runtime.block_on(future),
    );
    println!("contract\t{spawn:.0}\t{join:.0}");
}
