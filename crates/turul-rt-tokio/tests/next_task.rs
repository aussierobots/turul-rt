//! Where Tokio puts the task a running task spawns, the behaviour native's private next-task slot is compared with.

// Plain tokio is the thing being observed.
#![allow(clippy::disallowed_methods)]

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// An idle worker does not take it: it waits for the poll that spawned it, and runs when that ends.
#[test]
fn a_spawned_task_waits_for_the_poll_that_spawned_it() {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .build()
        .expect("starts");
    let ran = Arc::new(AtomicBool::new(false));
    let seen = Arc::clone(&ran);
    let parent = runtime.spawn(async move {
        // Long enough for the other worker to park.
        std::thread::sleep(Duration::from_millis(100));
        let child = {
            let seen = Arc::clone(&seen);
            tokio::spawn(async move { seen.store(true, Ordering::Release) })
        };
        std::thread::sleep(Duration::from_millis(500));
        (seen.load(Ordering::Acquire), child)
    });
    let ran_during_the_poll = runtime.block_on(async {
        let (during, child) = parent.await.expect("the parent ran");
        child.await.expect("the child ran");
        during
    });
    assert!(!ran_during_the_poll);
    assert!(ran.load(Ordering::Acquire));
}
