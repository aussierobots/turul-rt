//! A native runtime dropped from its own tasks, on the candidate that `TURUL_RT_NATIVE_CANDIDATE` names.

// The threads here stand for code outside the runtime.
#![allow(clippy::disallowed_methods)]

use turul_rt_native::{Candidate, Runtime};

#[path = "../../turul-rt-core/tests/common/destruction.rs"]
mod destruction;

/// A first-party scheduler closes its queues, so a wake that arrives late drops the task.
#[test]
fn first_party_schedulers_cancel_tasks_woken_while_the_runtime_is_dropped() {
    for candidate in Candidate::ALL {
        if candidate != Candidate::Reference {
            destruction::woken_from_outside_while_dropped(
                || Runtime::multi_thread_with(candidate, 4).unwrap(),
                50,
            );
        }
    }
}

/// The reference scheduler does not always: `async-executor` empties its queue once when it is dropped and does not
/// close it, so a task woken just then can stay queued for ever. Run it by name to see whether that still holds.
#[test]
#[ignore = "async-executor can leave a task queued for ever when it is woken while the executor is dropped"]
fn the_reference_scheduler_cancels_tasks_woken_while_the_runtime_is_dropped() {
    destruction::woken_from_outside_while_dropped(
        || Runtime::multi_thread_with(Candidate::Reference, 4).unwrap(),
        2_000,
    );
}
