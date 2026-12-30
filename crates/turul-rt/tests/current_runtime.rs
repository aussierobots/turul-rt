//! The functions that act on the current runtime.

// Threads and several backends; `wasm.rs` checks these functions on WebAssembly.
#![cfg(all(
    any(feature = "native", feature = "tokio"),
    not(target_arch = "wasm32")
))]

use std::panic::{AssertUnwindSafe, catch_unwind};

use turul_rt::prelude::*;

fn runtimes() -> Vec<Runtime> {
    turul_rt::available()
        .into_iter()
        .map(|backend| {
            Runtime::builder()
                .backend(backend)
                .worker_threads(2)
                .build()
                .expect("a runtime")
        })
        .collect()
}

#[test]
fn everyday_work_needs_no_handle() {
    for runtime in runtimes() {
        runtime.block_on(async {
            let task = spawn(async {
                sleep(Duration::from_millis(5)).await;
                42
            });
            let answer = timeout(Duration::from_secs(5), task).await;
            assert_eq!(answer.expect("in time").expect("finished"), 42);

            let before = RuntimeHandle::current().now();
            sleep_until(before + Duration::from_millis(5)).await;
            assert!(RuntimeHandle::current().now() >= before + Duration::from_millis(5));

            let late = timeout(Duration::from_millis(5), sleep(Duration::from_secs(60)));
            assert_eq!(late.await, Err(Elapsed));

            let job = spawn_blocking(|| 7).expect("a place for one job");
            assert_eq!(job.await.expect("the job ran"), 7);
        });
    }
}

#[test]
fn a_time_limit_on_a_handle_leaves_the_task_running_until_it_is_aborted() {
    for runtime in runtimes() {
        runtime.block_on(async {
            let mut task = spawn(sleep(Duration::from_secs(60)));
            assert!(timeout(Duration::from_millis(5), &mut task).await.is_err());
            assert!(!task.is_finished());
            task.abort();
            assert!(task.await.expect_err("aborted").is_cancelled());
        });
    }
}

#[test]
fn each_acts_on_the_runtime_that_is_current_where_it_is_used() {
    let runtimes = runtimes();
    let other = Runtime::builder()
        .backend(turul_rt::available()[0])
        .current_thread()
        .build()
        .expect("a runtime");
    for runtime in runtimes {
        // Made while nothing is current, limited once a runtime is.
        let limited = timeout(Duration::from_millis(5), std::future::pending::<()>());
        assert_eq!(runtime.block_on(limited), Err(Elapsed));

        let handle = other.handle();
        let mut inner = None;
        runtime.block_on(async {
            let _entered = handle.enter();
            inner = Some(spawn(async { 1 }));
        });
        let inner = inner.expect("spawned");
        assert_eq!(other.block_on(inner).expect("the other runtime ran it"), 1);
    }
}

#[test]
fn outside_a_runtime_each_says_there_is_none() {
    let said = |f: &dyn Fn()| {
        let payload = catch_unwind(AssertUnwindSafe(f)).expect_err("no runtime, no panic");
        payload
            .downcast_ref::<String>()
            .map(String::as_str)
            .or_else(|| payload.downcast_ref::<&str>().copied())
            .expect("a message")
            .to_owned()
    };
    let expected = said(&|| drop(RuntimeHandle::current()));
    assert_eq!(said(&|| drop(spawn(async {}))), expected);
    assert_eq!(said(&|| drop(sleep(Duration::from_secs(1)))), expected);
    assert_eq!(said(&|| drop(spawn_blocking(|| ()))), expected);
}

/// A name an application already has wins over the prelude's.
#[allow(
    clippy::disallowed_methods,
    reason = "the standard library's own spawn is what is imported"
)]
mod beside_the_standard_library {
    use std::thread::{sleep, spawn};

    use turul_rt::prelude::*;

    #[test]
    fn an_explicit_import_is_not_ambiguous() {
        sleep(std::time::Duration::from_millis(1));
        spawn(|| ()).join().expect("a thread");
        let _ = Duration::ZERO;
    }
}
