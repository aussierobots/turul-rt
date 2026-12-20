//! A spawn on the native backend allocates once: the executor's task record is the only block. This file holds one
//! test because the allocation profiler is process-wide.

use turul_rt_native::Runtime;

#[global_allocator]
static ALLOCATOR: dhat::Alloc = dhat::Alloc;

const SPAWNS: usize = 10_000;

#[test]
fn a_spawn_allocates_once() {
    let _profiler = dhat::Profiler::builder().testing().build();
    // No worker runs and nothing blocks on the runtime, so a spawn is only the spawn.
    let runtime = Runtime::current_thread().expect("runtime builds");
    let handle = runtime.handle();
    let mut joins = Vec::with_capacity(SPAWNS);
    // The first spawn warms the thread-local and lazily built state, which belongs to no spawn in particular.
    drop(handle.spawn(async {}));
    let before = dhat::HeapStats::get().total_blocks;
    for _ in 0..SPAWNS {
        joins.push(handle.spawn(async {}));
    }
    let after = dhat::HeapStats::get().total_blocks;
    drop(joins);
    let per_spawn = (after - before) as f64 / SPAWNS as f64;
    println!("blocks per spawn on native: {per_spawn:.4}");
    assert!(
        (1.0..1.1).contains(&per_spawn),
        "{per_spawn} blocks per spawn"
    );
}
