//! The runtime stress checks on the native backend, in multi-thread and current-thread flavours.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::time::Duration;

use turul_rt_core::conformance;
use turul_rt_native::Runtime;

/// Far longer than any check takes; a check that exceeds it is stuck.
const CHECK_LIMIT: Duration = Duration::from_secs(120);

#[test]
fn every_stress_check_passes_on_every_flavour() {
    let runtimes = [
        (
            "multi-thread",
            Runtime::multi_thread(6).expect("multi-thread runtime builds"),
        ),
        (
            "current-thread",
            Runtime::current_thread().expect("current-thread runtime builds"),
        ),
    ];
    let mut failed = Vec::new();
    for (flavour, runtime) in &runtimes {
        let handle = runtime.handle();
        for check in conformance::STRESS {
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
    assert!(failed.is_empty(), "stress checks failed: {failed:?}");
}
