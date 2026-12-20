//! Allocation counts of a spawn, on a backend whose executor allocates the task record and on one that receives the
//! wrapped form (which allocates twice, before the backend allocates anything for it). This file holds one test because the allocation profiler is process-wide.

mod common;

use std::sync::Arc;

use async_executor::Executor;
use common::Manual;
use turul_rt::{Backend, BoxFuture, ErasedTask, Instant, RuntimeHandle, SystemTime};

#[global_allocator]
static ALLOCATOR: dhat::Alloc = dhat::Alloc;

/// Owns an executor that nothing runs, so a spawn is only the spawn.
struct Idle(Arc<Executor<'static>>);

impl Backend for Idle {
    fn spawn(&self, _task: ErasedTask) {
        unreachable!("an executor backend receives no wrapped task");
    }

    fn executor(&self) -> Option<Arc<Executor<'static>>> {
        Some(Arc::clone(&self.0))
    }

    fn sleep_until(&self, _deadline: Instant) -> BoxFuture<'static, ()> {
        Box::pin(async {})
    }

    #[allow(clippy::disallowed_methods)]
    fn now(&self) -> Instant {
        Instant::now()
    }

    #[allow(clippy::disallowed_methods)]
    fn wall_now(&self) -> SystemTime {
        SystemTime::now()
    }
}

const SPAWNS: usize = 10_000;

/// Heap blocks allocated while spawning `SPAWNS` trivial tasks on `handle`.
fn blocks_for_spawns(handle: &RuntimeHandle) -> u64 {
    let mut joins = Vec::with_capacity(SPAWNS);
    // The first spawn warms the thread-local and lazily built state, which belongs to no spawn in particular.
    drop(handle.spawn(async {}));
    let before = dhat::HeapStats::get().total_blocks;
    for _ in 0..SPAWNS {
        joins.push(handle.spawn(async {}));
    }
    let after = dhat::HeapStats::get().total_blocks;
    drop(joins);
    after - before
}

#[test]
fn a_spawn_allocates_once_on_an_executor_backend_and_twice_when_wrapped() {
    let _profiler = dhat::Profiler::builder().testing().build();

    let executor = Arc::new(Executor::new());
    let owned = blocks_for_spawns(&RuntimeHandle::new(Idle(Arc::clone(&executor))));
    drop(executor);

    let manual = Manual::default();
    let wrapped = blocks_for_spawns(&RuntimeHandle::new(manual.clone()));
    manual.drop_tasks();

    println!("blocks per spawn: executor {owned}/{SPAWNS}, wrapped {wrapped}/{SPAWNS}");
    let per_spawn = |blocks: u64| blocks as f64 / SPAWNS as f64;
    // The executor's queue and registry grow in blocks as tasks pile up, a small fraction of a block per spawn. The
    // wrapped form allocates the shared record and the boxed task, and the backend then allocates its own record
    // for the box, which `Manual` does not (it keeps the box in a list that grows in blocks).
    assert!(
        (1.0..1.1).contains(&per_spawn(owned)),
        "executor spawn: {} blocks per spawn",
        per_spawn(owned)
    );
    assert!(
        (2.0..2.1).contains(&per_spawn(wrapped)),
        "wrapped spawn: {} blocks per spawn",
        per_spawn(wrapped)
    );
}
