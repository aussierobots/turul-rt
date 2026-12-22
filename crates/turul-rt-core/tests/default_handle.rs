//! The process default handle. It is process-wide state, so this file holds one test and runs in its own process.

mod common;

use common::Manual;
use turul_rt_core::RuntimeHandle;

#[test]
fn the_default_is_set_once_and_a_running_task_overrides_it() {
    let default_backend = Manual::default();
    let default = RuntimeHandle::new(default_backend.clone());
    let other_backend = Manual::default();
    let other = RuntimeHandle::new(other_backend.clone());

    assert_eq!(RuntimeHandle::try_current(), None);
    assert!(RuntimeHandle::set_default(default.clone()).is_ok());
    assert_eq!(
        RuntimeHandle::set_default(other.clone()),
        Err(other.clone())
    );
    assert_eq!(RuntimeHandle::current(), default);

    let task = other.spawn(async { RuntimeHandle::current() });
    other_backend.run();
    let mut task = task;
    match common::poll_join(&mut task) {
        std::task::Poll::Ready(Ok(seen)) => assert_eq!(seen, other),
        other => panic!("task did not finish: {other:?}"),
    }
    assert_eq!(RuntimeHandle::current(), default);
    let _ = default_backend;
}
