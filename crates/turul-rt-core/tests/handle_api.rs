//! `RuntimeHandle` and its clocks and sleep, on a backend the test drives by hand.

mod common;

use std::future::Future;
use std::pin::pin;
use std::task::{Context, Poll, Waker};

use common::{Manual, poll_join};
use turul_rt_core::{Duration, RuntimeHandle};

fn handle() -> (RuntimeHandle, Manual) {
    let backend = Manual::default();
    (RuntimeHandle::new(backend.clone()), backend)
}

#[test]
fn a_spawned_task_returns_its_output_through_its_handle() {
    let (handle, backend) = handle();
    let mut task = handle.spawn(async { "output" });
    assert!(
        poll_join(&mut task).is_pending(),
        "the task ran before the backend polled it"
    );
    backend.run();
    assert!(matches!(poll_join(&mut task), Poll::Ready(Ok("output"))));
}

#[test]
fn a_detached_task_keeps_running() {
    let (handle, backend) = handle();
    let (tx, rx) = std::sync::mpsc::channel();
    drop(handle.spawn(async move { tx.send(1).unwrap() }));
    backend.run();
    assert_eq!(rx.try_recv(), Ok(1));
}

#[test]
fn the_monotonic_clock_never_goes_backwards() {
    let (handle, _backend) = handle();
    let first = handle.now();
    let second = handle.now();
    assert!(second >= first);
    assert!(handle.now() + Duration::from_secs(1) > first);
}

#[test]
fn the_wall_clock_reads_a_time_after_the_unix_epoch() {
    let (handle, _backend) = handle();
    let since = handle
        .wall_now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("the wall clock is after the epoch");
    assert!(since > Duration::from_secs(1_700_000_000));
}

#[test]
fn a_sleep_is_a_future_that_the_backend_completes() {
    let (handle, _backend) = handle();
    let sleep = handle.sleep_until(handle.now() + Duration::from_secs(1));
    let polled = pin!(sleep).poll(&mut Context::from_waker(Waker::noop()));
    assert!(
        polled.is_ready(),
        "the hand-driven backend completes a sleep at once"
    );
}

#[test]
fn clones_are_equal_and_separate_handles_are_not() {
    let (a, _) = handle();
    let (b, _) = handle();
    assert_eq!(a, a.clone());
    assert_ne!(a, b);
}

#[test]
fn a_handle_prints_without_its_backend() {
    let (handle, _) = handle();
    assert_eq!(format!("{handle:?}"), "RuntimeHandle { .. }");
}

#[test]
fn a_scope_from_a_handle_spawns_on_that_handles_backend() {
    let (handle, backend) = handle();
    let scope = handle.scope();
    let mut task = scope.spawn(async { RuntimeHandle::current() });
    backend.run();
    let Poll::Ready(Ok(seen)) = poll_join(&mut task) else {
        panic!("the scope task did not finish");
    };
    assert_eq!(seen, handle);
}

#[test]
fn a_timeout_asks_for_a_sleep_only_when_its_future_has_to_wait() {
    let backend = Manual::default();
    let handle = RuntimeHandle::new(backend.clone());
    let mut cx = Context::from_waker(Waker::noop());

    let ready = pin!(handle.timeout(Duration::from_secs(1), async { 7 })).poll(&mut cx);
    assert!(matches!(ready, Poll::Ready(Ok(7))));
    assert_eq!(backend.sleeps(), 0);

    // The hand-driven backend completes a sleep at once, so a future that waits has its time run out.
    let waiting =
        pin!(handle.timeout(Duration::from_secs(1), std::future::pending::<()>())).poll(&mut cx);
    assert!(matches!(waiting, Poll::Ready(Err(_))));
    assert_eq!(backend.sleeps(), 1);
}
