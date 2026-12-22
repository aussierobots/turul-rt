//! The paused clock of the tokio backend, driven through `#[turul_rt::test]`.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant as RealInstant;

use turul_rt_core::{Duration, RuntimeHandle};
use turul_rt_tokio::{Runtime, advance};

// The test reads the real clock, which clippy.toml forbids elsewhere, to show the paused clock is not it.
#[allow(clippy::disallowed_methods)]
#[turul_rt::test(runtime = Runtime, start_paused)]
async fn a_sleep_takes_no_real_time() {
    let handle = RuntimeHandle::current();
    let real_start = RealInstant::now();
    let start = handle.now();
    handle.sleep_until(start + Duration::from_secs(3)).await;
    assert!(handle.now() - start >= Duration::from_secs(3));
    assert!(real_start.elapsed() < std::time::Duration::from_secs(1));
}

#[turul_rt::test(runtime = Runtime, start_paused)]
async fn a_timer_fires_only_once_the_clock_reaches_it() {
    let handle = RuntimeHandle::current();
    let fired = Arc::new(AtomicBool::new(false));
    let deadline = handle.now() + Duration::from_secs(10);
    let task = {
        let (handle, fired) = (handle.clone(), Arc::clone(&fired));
        handle.clone().spawn(async move {
            handle.sleep_until(deadline).await;
            fired.store(true, Ordering::SeqCst);
        })
    };
    advance(Duration::from_secs(9)).await;
    assert!(!fired.load(Ordering::SeqCst), "fired a second early");
    advance(Duration::from_secs(1)).await;
    task.await.expect("the task finishes");
    assert!(fired.load(Ordering::SeqCst), "did not fire at its deadline");
}

#[turul_rt::test(runtime = Runtime, start_paused)]
async fn timers_due_in_one_advance_fire_in_deadline_order() {
    let handle = RuntimeHandle::current();
    let order = Arc::new(std::sync::Mutex::new(Vec::new()));
    let start = handle.now();
    let tasks: Vec<_> = [30u64, 10, 20]
        .into_iter()
        .map(|seconds| {
            let (handle, order) = (handle.clone(), Arc::clone(&order));
            handle.clone().spawn(async move {
                handle
                    .sleep_until(start + Duration::from_secs(seconds))
                    .await;
                order.lock().unwrap().push(seconds);
            })
        })
        .collect();
    advance(Duration::from_secs(60)).await;
    for task in tasks {
        task.await.expect("the task finishes");
    }
    assert_eq!(*order.lock().unwrap(), [10, 20, 30]);
}

#[turul_rt::test(runtime = Runtime, start_paused)]
async fn the_clock_does_not_move_while_the_test_runs() {
    let handle = RuntimeHandle::current();
    let first = handle.now();
    std::thread::sleep(std::time::Duration::from_millis(20));
    assert_eq!(handle.now(), first);
}

#[turul_rt::test(runtime = Runtime)]
async fn a_test_without_a_paused_clock_runs_on_the_real_one() {
    let handle = RuntimeHandle::current();
    let first = handle.now();
    handle.sleep_until(first + Duration::from_millis(5)).await;
    assert!(handle.now() - first >= Duration::from_millis(5));
}

#[turul_rt::test(runtime = Runtime, worker_threads = 2)]
async fn a_multi_thread_test_runs_tasks_on_worker_threads() {
    let test_thread = std::thread::current().id();
    let task_thread = RuntimeHandle::current()
        .spawn(async { std::thread::current().id() })
        .await
        .expect("the task finishes");
    assert_ne!(task_thread, test_thread);
}

#[turul_rt::test(runtime = Runtime)]
async fn a_test_without_worker_threads_runs_tasks_on_the_test_thread() {
    let test_thread = std::thread::current().id();
    let task_thread = RuntimeHandle::current()
        .spawn(async { std::thread::current().id() })
        .await
        .expect("the task finishes");
    assert_eq!(task_thread, test_thread);
}

#[turul_rt::test(runtime = Runtime)]
#[should_panic(expected = "expected: the test body ran")]
async fn attributes_and_panics_pass_through() {
    panic!("expected: the test body ran");
}

#[turul_rt::test(runtime = Runtime)]
async fn a_test_may_return_a_result() -> Result<(), Box<dyn std::error::Error>> {
    let value = RuntimeHandle::current()
        .spawn(async { "5".parse::<u32>() })
        .await??;
    assert_eq!(value, 5);
    Ok(())
}

#[test]
fn a_paused_clock_cannot_be_combined_with_worker_threads() {
    use turul_rt_core::testing::{TestOptions, TestRuntime};
    let mut options = TestOptions::default();
    options.start_paused = true;
    options.worker_threads = Some(2);
    let Err(error) = Runtime::new(&options) else {
        panic!("a paused multi-thread runtime was built");
    };
    assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput);
}
