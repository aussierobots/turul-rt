//! Runs the turul-rt-core conformance checks on the tokio backend, in multi-thread and current-thread flavours.
//! Each check runs once per flavour, and a failure names the check and the flavour.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::time::Duration;

use turul_rt_core::conformance;
use turul_rt_tokio::Runtime;

const WORKERS: usize = 6;

/// Far longer than any check takes; a check that exceeds it is stuck.
const CHECK_LIMIT: Duration = Duration::from_secs(30);

/// Runs every conformance check on every flavour and reports all the failures together.
#[test]
fn every_check_passes_on_every_flavour() {
    let runtimes = [
        (
            "multi-thread",
            Runtime::multi_thread(WORKERS).expect("multi-thread runtime builds"),
        ),
        (
            "current-thread",
            Runtime::current_thread().expect("current-thread runtime builds"),
        ),
    ];
    let mut failed = Vec::new();
    for (flavour, runtime) in &runtimes {
        let handle = runtime.handle();
        for check in conformance::CHECKS {
            let run = AssertUnwindSafe(|| {
                runtime.block_on(conformance::within(
                    &handle,
                    CHECK_LIMIT,
                    (check.run)(&handle),
                ));
            });
            if catch_unwind(run).is_err() {
                failed.push(format!("{} on {flavour}", check.name));
            }
        }
    }
    assert!(failed.is_empty(), "conformance checks failed: {failed:?}");
}

/// A handle's timer belongs to its own runtime, wherever the sleep is created and wherever it is awaited.
#[test]
fn sleep_belongs_to_its_own_runtime() {
    let owner = Runtime::multi_thread(WORKERS).expect("multi-thread runtime builds");
    let handle = owner.handle();
    let soon = || handle.now() + Duration::from_millis(5);

    let outside_any_runtime = handle.sleep_until(soon());

    let other = Runtime::current_thread().expect("current-thread runtime builds");
    let mut inside_another_runtime = None;
    other.block_on(async {
        inside_another_runtime = Some(handle.sleep_until(soon()));
    });
    drop(other);

    owner.block_on(async {
        outside_any_runtime.await;
        inside_another_runtime.expect("sleep was created").await;
    });
}

/// The root future of `block_on` sees the runtime's handle, as spawned tasks do, and the thread is left as it was.
#[test]
fn block_on_makes_the_runtime_current() {
    let runtime = Runtime::current_thread().expect("current-thread runtime builds");
    let handle = runtime.handle();
    assert_eq!(turul_rt_core::RuntimeHandle::try_current(), None);
    runtime.block_on(async {
        assert_eq!(turul_rt_core::RuntimeHandle::current(), handle);
    });
    assert_eq!(turul_rt_core::RuntimeHandle::try_current(), None);
}
