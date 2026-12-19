//! Runs the conformance checks on a backend whose executor allocates the task records.

mod common;

use common::executor::Runtime;
use turul_rt::Duration;
use turul_rt::conformance;

const WORKERS: usize = 4;

/// Far longer than any check takes; a check that exceeds it is stuck.
const CHECK_LIMIT: Duration = Duration::from_secs(30);

#[test]
fn every_check_passes() {
    let runtime = Runtime::new(WORKERS);
    let handle = runtime.handle();
    let mut failed = Vec::new();
    for check in conformance::CHECKS {
        let run = std::panic::AssertUnwindSafe(|| {
            runtime.block_on(conformance::within(
                &handle,
                CHECK_LIMIT,
                (check.run)(&handle),
            ));
        });
        if std::panic::catch_unwind(run).is_err() {
            failed.push(check.name);
        }
    }
    assert!(failed.is_empty(), "conformance checks failed: {failed:?}");
}
