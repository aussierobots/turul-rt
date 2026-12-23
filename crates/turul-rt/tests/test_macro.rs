//! `#[turul_rt::test]` and `TestRuntime`, on a runtime that records how it was built.

#![cfg(not(target_arch = "wasm32"))]

use std::cell::RefCell;
use std::future::Future;
use std::io;
use std::pin::pin;
use std::task::{Context, Poll, Waker};

use turul_rt::testing::{TestOptions, TestRuntime};

thread_local! {
    static BUILT_WITH: RefCell<Option<TestOptions>> = const { RefCell::new(None) };
}

fn built_with() -> TestOptions {
    BUILT_WITH.with(|slot| slot.borrow().clone().expect("a runtime was built"))
}

/// Runs a future that never waits, and records the options it was built with.
struct Immediate;

impl TestRuntime for Immediate {
    fn new(options: &TestOptions) -> io::Result<Self> {
        BUILT_WITH.with(|slot| *slot.borrow_mut() = Some(options.clone()));
        Ok(Self)
    }

    fn block_on<F: Future>(&self, future: F) -> F::Output {
        match pin!(future).poll(&mut Context::from_waker(Waker::noop())) {
            Poll::Ready(output) => output,
            Poll::Pending => panic!("the test future waited"),
        }
    }
}

#[turul_rt::test(runtime = Immediate)]
async fn the_defaults_build_a_runtime_without_a_paused_clock_or_workers() {
    assert_eq!(built_with(), TestOptions::default());
}

#[turul_rt::test(runtime = Immediate, start_paused)]
async fn start_paused_reaches_the_runtime() {
    assert!(built_with().start_paused);
    assert_eq!(built_with().worker_threads, None);
}

#[turul_rt::test(runtime = Immediate, worker_threads = 3)]
async fn worker_threads_reach_the_runtime() {
    assert_eq!(built_with().worker_threads, Some(3));
    assert!(!built_with().start_paused);
}

#[turul_rt::test(runtime = Immediate, start_paused, worker_threads = 2)]
async fn arguments_combine() {
    let mut expected = TestOptions::default();
    expected.start_paused = true;
    expected.worker_threads = Some(2);
    assert_eq!(built_with(), expected);
}

#[turul_rt::test(runtime = Immediate)]
async fn a_test_may_return_a_result() -> Result<(), std::num::ParseIntError> {
    assert_eq!("12".parse::<u8>()?, 12);
    Ok(())
}

#[turul_rt::test(runtime = Immediate)]
#[should_panic(expected = "expected: attributes pass through")]
async fn other_attributes_pass_through() {
    panic!("expected: attributes pass through");
}

#[turul_rt::test(runtime = Immediate)]
#[ignore = "shows that `ignore` is honoured"]
async fn an_ignored_test_is_not_run() {
    panic!("an ignored test ran");
}

mod options {
    use super::TestOptions;

    #[test]
    fn the_defaults_are_a_running_clock_on_the_test_thread() {
        let options = TestOptions::default();
        assert!(!options.start_paused);
        assert_eq!(options.worker_threads, None);
    }

    #[test]
    fn options_clone_compare_and_print() {
        let options = TestOptions::default();
        assert_eq!(options.clone(), options);
        assert!(format!("{options:?}").contains("start_paused"));
    }
}

/// Items of the test's own that share a name with what the attribute uses are still the test's.
fn runtime() -> u32 {
    7
}

#[turul_rt::test(runtime = Immediate)]
async fn the_attribute_hides_none_of_the_callers_names() {
    let options = 1;
    assert_eq!(runtime() + options, 8);
}
