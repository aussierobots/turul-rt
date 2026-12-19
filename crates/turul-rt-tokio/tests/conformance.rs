//! Runs the turul-rt conformance checks on the tokio backend, in multi-thread and current-thread flavours.
//! Each check runs once per flavour, so a failure names the check and the flavour.

use std::time::Duration;

use turul_rt::conformance;
use turul_rt_tokio::Runtime;

const WORKERS: usize = 6;

/// Far longer than any check takes; a check that exceeds it is stuck.
const CHECK_LIMIT: Duration = Duration::from_secs(30);

macro_rules! conformance_test {
    ($($name:ident => $check:path;)+) => {$(
        #[test]
        fn $name() {
            let runtimes = [
                Runtime::multi_thread(WORKERS).expect("multi-thread runtime builds"),
                Runtime::current_thread().expect("current-thread runtime builds"),
            ];
            for runtime in &runtimes {
                let handle = runtime.handle();
                runtime.block_on(conformance::within(&handle, CHECK_LIMIT, $check(&handle)));
            }
        }
    )+};
}

conformance_test! {
    spawn_join => conformance::check_spawn_join;
    pingpong => conformance::check_pingpong;
    abort => conformance::check_abort;
    panic_is_reported => conformance::check_panic;
    task_context => conformance::check_task_context;
    detach_keeps_running => conformance::check_detach;
    scope_cancels_on_drop => conformance::check_scope_cancels_on_drop;
    scope_nesting => conformance::check_scope_nesting;
    cancellation_token => conformance::check_token;
    mpsc_bounded => conformance::check_mpsc;
    monotonic_time => conformance::check_time;
    all_checks_in_order => conformance::run_all;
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
    assert_eq!(turul_rt::RuntimeHandle::try_current(), None);
    runtime.block_on(async {
        assert_eq!(turul_rt::RuntimeHandle::current(), handle);
    });
    assert_eq!(turul_rt::RuntimeHandle::try_current(), None);
}
