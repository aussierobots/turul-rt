//! Heap blocks that spawning, running and joining a task allocates. One test, because the allocation profiler is
//! process-wide.

use async_io::block_on;
use turul_rt_executor::{Executor, LocalWake};

#[global_allocator]
static ALLOCATOR: dhat::Alloc = dhat::Alloc;

const TASKS: usize = 10_000;

/// The blocks allocated by spawning `TASKS` trivial tasks, and by running and joining them, once the queue and the
/// registry have grown to hold that many.
fn blocks(executor: &Executor) -> (u64, u64) {
    for _ in 0..TASKS {
        executor.spawn(async {}).detach();
    }
    while executor.try_tick() {}
    let mut joins = Vec::with_capacity(TASKS);
    let before = dhat::HeapStats::get().total_blocks;
    for _ in 0..TASKS {
        joins.push(executor.spawn(async {}));
    }
    let spawned = dhat::HeapStats::get().total_blocks;
    while executor.try_tick() {}
    for join in joins {
        block_on(join);
    }
    let finished = dhat::HeapStats::get().total_blocks;
    (spawned - before, finished - before)
}

#[test]
fn a_spawn_allocates_once_and_running_it_allocates_nothing() {
    let _profiler = dhat::Profiler::builder().testing().build();
    for (name, executor) in [
        ("shared queue", Executor::new(4)),
        (
            "local queues",
            Executor::with_local_queues(4, LocalWake::Surplus),
        ),
    ] {
        let (spawned, finished) = blocks(&executor);
        println!(
            "{name}: blocks per task, spawned {spawned}/{TASKS}, run and joined {finished}/{TASKS}"
        );
        // The queue grows in blocks that hold dozens of tasks, a small fraction of a block per spawn.
        let per_task = |blocks: u64| blocks as f64 / TASKS as f64;
        assert!(
            (1.0..1.1).contains(&per_task(spawned)),
            "{name}: {} blocks per spawn",
            per_task(spawned)
        );
        assert!(
            per_task(finished - spawned) < 0.01,
            "{name}: running and joining allocated {} blocks per task",
            per_task(finished - spawned)
        );
    }
}
