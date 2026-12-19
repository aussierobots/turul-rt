//! `JoinHandle` behaviour that depends on other threads finishing the task.

use std::future::Future;
use std::pin::pin;
use std::task::{Context, Poll, Waker};

use turul_rt_tokio::Runtime;

/// Once `is_finished` is true, the output is ready: the handle can be polled once and must not be pending.
#[test]
fn a_finished_task_has_its_output_ready() {
    let runtime = Runtime::multi_thread(4).expect("runtime builds");
    let handle = runtime.handle();
    let mut cx = Context::from_waker(Waker::noop());
    for _ in 0..300_000 {
        let mut task = handle.spawn(async { 7u64 });
        while !task.is_finished() {
            std::hint::spin_loop();
        }
        let polled = pin!(&mut task).poll(&mut cx);
        assert!(
            matches!(polled, Poll::Ready(Ok(7))),
            "is_finished was true but polling gave {polled:?}"
        );
    }
}
