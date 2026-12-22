//! A tokio runtime dropped from its own tasks.

// The threads here stand for code outside the runtime.
#![allow(clippy::disallowed_methods)]

use turul_rt_tokio::Runtime;

#[path = "../../turul-rt-core/tests/common/destruction.rs"]
mod destruction;

#[test]
fn tasks_woken_while_the_runtime_is_dropped_are_cancelled() {
    destruction::woken_from_outside_while_dropped(|| Runtime::multi_thread(4).unwrap(), 100);
}
