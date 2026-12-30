//! The public surface of the tokio backend's `Runtime`.

use turul_rt_core::testing::{TestOptions, TestRuntime};
use turul_rt_core::{Duration, RuntimeHandle};
use turul_rt_tokio::Runtime;

#[test]
fn every_call_to_handle_returns_the_same_handle() {
    let runtime = Runtime::current_thread().expect("runtime builds");
    assert_eq!(runtime.handle(), runtime.handle());
    let other = Runtime::current_thread().expect("runtime builds");
    assert_ne!(runtime.handle(), other.handle());
}

#[test]
fn block_on_returns_the_future_output_on_both_flavours() {
    assert_eq!(Runtime::current_thread().unwrap().block_on(async { 3 }), 3);
    assert_eq!(Runtime::multi_thread(2).unwrap().block_on(async { 4 }), 4);
}

#[test]
fn a_task_pending_when_the_runtime_drops_is_cancelled() {
    let runtime = Runtime::multi_thread(1).expect("runtime builds");
    let handle = runtime.handle();
    let task = handle.spawn(std::future::pending::<()>());
    drop(runtime);
    let outcome = Runtime::current_thread().unwrap().block_on(task);
    assert!(outcome.expect_err("the runtime is gone").is_cancelled());
}

#[test]
fn spawning_through_a_handle_whose_runtime_is_gone_ends_cancelled() {
    let runtime = Runtime::current_thread().expect("runtime builds");
    let handle = runtime.handle();
    drop(runtime);
    let task = handle.spawn(async { 1 });
    let outcome = Runtime::current_thread().unwrap().block_on(task);
    assert!(outcome.expect_err("the runtime is gone").is_cancelled());
}

#[test]
fn the_monotonic_clock_follows_a_real_sleep() {
    let runtime = Runtime::current_thread().expect("runtime builds");
    let handle = runtime.handle();
    runtime.block_on(async {
        let start = handle.now();
        handle.sleep_until(start + Duration::from_millis(30)).await;
        assert!(handle.now() - start >= Duration::from_millis(30));
    });
}

#[test]
fn the_wall_clock_is_a_real_date() {
    let runtime = Runtime::current_thread().expect("runtime builds");
    let seconds = runtime
        .handle()
        .wall_now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("after the epoch");
    assert!(seconds > Duration::from_secs(1_700_000_000));
}

#[test]
fn the_test_runtime_builds_both_flavours_without_a_paused_clock() {
    let current = <Runtime as TestRuntime>::new(&TestOptions::default()).expect("builds");
    assert_eq!(TestRuntime::block_on(&current, async { 5 }), 5);
    let mut options = TestOptions::default();
    options.worker_threads = Some(2);
    let multi = <Runtime as TestRuntime>::new(&options).expect("builds");
    assert_eq!(TestRuntime::block_on(&multi, async { 6 }), 6);
}

#[cfg(not(feature = "test-util"))]
#[test]
fn a_paused_clock_is_refused_without_the_test_util_feature() {
    let mut options = TestOptions::default();
    options.start_paused = true;
    let Err(error) = <Runtime as TestRuntime>::new(&options) else {
        panic!("a paused clock was built without the feature");
    };
    assert_eq!(error.kind(), std::io::ErrorKind::Unsupported);
}

#[test]
fn the_runtime_is_current_inside_block_on_and_not_after() {
    let runtime = Runtime::current_thread().expect("runtime builds");
    assert_eq!(RuntimeHandle::try_current(), None);
    runtime.block_on(async {
        assert_eq!(RuntimeHandle::try_current(), Some(runtime.handle()));
    });
    assert_eq!(RuntimeHandle::try_current(), None);
}

#[test]
fn timeout_returns_the_output_or_drops_the_future_at_the_deadline() {
    use std::time::Duration;
    let runtime = Runtime::current_thread().expect("runtime builds");
    let handle = runtime.handle();
    runtime.block_on(async {
        let quick = handle.timeout(Duration::from_secs(5), async { 7 }).await;
        assert_eq!(quick, Ok(7));
        let slow = handle
            .timeout(Duration::from_millis(10), std::future::pending::<()>())
            .await;
        assert_eq!(slow, Err(turul_rt_core::Elapsed));
    });
}

// The threads here stand for code outside the runtime.
#[allow(clippy::disallowed_methods)]
#[test]
fn a_shutdown_grace_bounds_the_wait_for_tokios_own_blocking_work() {
    let runtime = Runtime::multi_thread(2).expect("builds");
    let (started, waiting) = std::sync::mpsc::channel();
    let (release, held) = std::sync::mpsc::channel::<()>();
    // What tokio resolves names and reads files on, which the runtime's own limits do not count.
    runtime.handle().spawn(async move {
        drop(tokio::task::spawn_blocking(move || {
            started.send(()).expect("the test waits");
            let _ = held.recv();
        }));
    });
    waiting.recv().expect("the work starts");
    let (returned, done) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        runtime.shutdown_timeout(std::time::Duration::from_millis(100));
        let _ = returned.send(());
    });
    let ended = done.recv_timeout(std::time::Duration::from_secs(20));
    drop(release);
    assert!(ended.is_ok(), "the shutdown outlived its grace");
}
