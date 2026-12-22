//! Heap allocations per spawn and join, through the contract and through plain tokio, on a current-thread runtime so
//! that every allocation happens on the measuring thread. Prints one TSV line per series and fails if the contract
//! allocates more than two things beyond what tokio does.
//!
//! This test has its own `main` because the default test harness allocates on other threads.

// Plain tokio is the thing being compared against.
#![allow(clippy::disallowed_methods)]

use std::future::Future;

use turul_rt_core::{Backend, BoxFuture, ErasedTask, Instant, RuntimeHandle, SystemTime};
use turul_rt_tokio::Runtime;

#[global_allocator]
static ALLOCATOR: dhat::Alloc = dhat::Alloc;

const WARM_UP: u64 = 1_000;
const SPAWNS: u64 = 10_000;

/// What the contract may allocate per spawn beyond plain tokio's one task allocation: the boxed task future that
/// crosses the backend boundary, and the state the task shares with its handle.
const EXTRA_ALLOCATIONS: f64 = 2.0;

struct Cost {
    allocations: f64,
    bytes: f64,
}

/// Runs `spawn_and_join(n)` to completion with `block_on`, once to warm up and once measured, and reports the cost
/// per spawn.
fn measure<F, Fut>(block_on: impl Fn(Fut), spawn_and_join: F) -> Cost
where
    F: Fn(u64) -> Fut,
    Fut: Future<Output = ()>,
{
    block_on(spawn_and_join(WARM_UP));
    let before = dhat::HeapStats::get();
    block_on(spawn_and_join(SPAWNS));
    let after = dhat::HeapStats::get();
    Cost {
        allocations: (after.total_blocks - before.total_blocks) as f64 / SPAWNS as f64,
        bytes: (after.total_bytes - before.total_bytes) as f64 / SPAWNS as f64,
    }
}

/// A backend that drops every task, which isolates what turul-rt-core itself allocates for a spawn.
struct Dropping;

impl Backend for Dropping {
    fn spawn(&self, _task: ErasedTask) {}

    fn sleep_until(&self, _deadline: Instant) -> BoxFuture<'static, ()> {
        Box::pin(async {})
    }

    fn now(&self) -> Instant {
        Instant::now()
    }

    fn wall_now(&self) -> SystemTime {
        SystemTime::now()
    }
}

fn main() {
    let _profiler = dhat::Profiler::builder().testing().build();

    let plain_runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("tokio runtime builds");
    let plain = measure(
        |future| plain_runtime.block_on(future),
        |n| async move {
            for _ in 0..n {
                tokio::spawn(async { 7u64 }).await.expect("task completes");
            }
        },
    );

    let runtime = Runtime::current_thread().expect("runtime builds");
    let handle = runtime.handle();
    let contract = measure(
        |future| runtime.block_on(future),
        |n| {
            let handle = handle.clone();
            async move {
                for _ in 0..n {
                    handle.spawn(async { 7u64 }).await.expect("task completes");
                }
            }
        },
    );

    let dropping = RuntimeHandle::new(Dropping);
    let own = measure(
        |future| runtime.block_on(future),
        |n| {
            let dropping = dropping.clone();
            async move {
                for _ in 0..n {
                    drop(dropping.spawn(async { 7u64 }));
                }
            }
        },
    );

    println!("series\tallocations_per_spawn\tbytes_per_spawn");
    for (series, cost) in [
        ("plain_tokio", &plain),
        ("contract", &contract),
        ("contract_without_backend", &own),
    ] {
        println!("{series}\t{:.2}\t{:.0}", cost.allocations, cost.bytes);
    }

    assert!(
        contract.allocations <= plain.allocations + EXTRA_ALLOCATIONS,
        "the contract allocates {:.2} per spawn against {:.2} for plain tokio",
        contract.allocations,
        plain.allocations
    );
}
