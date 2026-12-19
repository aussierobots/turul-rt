//! Executable runtime contract: the checks every backend must pass, and the workloads the benchmark harness times.
//!
//! Backends run the checks in their tests, and the harness times the workloads, so one definition serves both.
//! Each check asserts its own result: a failure is a contract violation, not a measurement.

use std::future::{Future, pending, poll_fn};
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::task::Poll;
use std::time::Duration;

use crate::sync::mpsc;
use crate::{CancellationToken, JoinError, JoinHandle, RuntimeHandle};

// ---- Workloads. Timed by the harness; each asserts that its values arrive intact.

/// Spawns `n` trivial tasks, then joins them in order.
pub async fn spawn_join(handle: &RuntimeHandle, n: usize) {
    let handles: Vec<_> = (0..n).map(|i| handle.spawn(async move { i })).collect();
    for (i, task) in handles.into_iter().enumerate() {
        assert_eq!(task.await, Ok(i));
    }
}

/// The caller and one echo task exchange `rounds` values over two capacity-1 channels.
pub async fn pingpong(handle: &RuntimeHandle, rounds: u64) {
    let (to_echo, from_caller) = mpsc::channel::<u64>(1);
    let (to_caller, from_echo) = mpsc::channel::<u64>(1);
    let echo = handle.spawn(async move {
        while let Some(value) = from_caller.recv().await {
            if to_caller.send(value).await.is_err() {
                break;
            }
        }
    });
    for i in 0..rounds {
        to_echo.send(i).await.expect("echo task is alive");
        assert_eq!(from_echo.recv().await, Some(i));
    }
    drop(to_echo);
    echo.await.expect("echo task completes");
}

/// One producer task sends `n` values over a channel of `capacity`; the caller receives them in order.
pub async fn mpsc_transfer(handle: &RuntimeHandle, n: u64, capacity: usize) {
    let (tx, rx) = mpsc::channel::<u64>(capacity);
    let producer = handle.spawn(async move {
        for i in 0..n {
            tx.send(i).await.expect("consumer is alive");
        }
    });
    let mut expected = 0;
    while let Some(value) = rx.recv().await {
        assert_eq!(value, expected);
        expected += 1;
    }
    assert_eq!(expected, n);
    producer.await.expect("producer completes");
}

/// Sleeps for `duration` and returns how much longer than requested the sleep took.
pub async fn sleep_lateness(handle: &RuntimeHandle, duration: Duration) -> Duration {
    let start = handle.now();
    handle.sleep_until(start + duration).await;
    let elapsed = handle.now() - start;
    assert!(
        elapsed >= duration,
        "sleep finished {:?} early",
        duration - elapsed
    );
    elapsed - duration
}

/// Parks one task on a token, cancels it after `park`, and returns the time from `cancel()` until the task has
/// finished.
pub async fn cancel_to_observe(handle: &RuntimeHandle, park: Duration) -> Duration {
    let token = CancellationToken::new();
    let observed = token.clone();
    let observer = handle.spawn(async move { observed.cancelled().await });
    sleep_lateness(handle, park).await;
    let start = handle.now();
    token.cancel();
    observer.await.expect("observer sees the cancel");
    handle.now() - start
}

// ---- Checks. Each asserts one part of the contract. `run_all` runs them in order.

/// Runs `check` and panics if it has not finished within `limit`, so a broken contract fails instead of hanging.
/// The limit is measured on `handle`'s own clock and timer.
pub async fn within<F: Future>(handle: &RuntimeHandle, limit: Duration, check: F) -> F::Output {
    let mut check = Box::pin(check);
    let mut deadline = handle.sleep_until(handle.now() + limit);
    poll_fn(|cx| {
        if let Poll::Ready(output) = check.as_mut().poll(cx) {
            return Poll::Ready(output);
        }
        assert!(
            Pin::new(&mut deadline).poll(cx).is_pending(),
            "check did not finish within {limit:?}"
        );
        Poll::Pending
    })
    .await
}

pub async fn check_spawn_join(handle: &RuntimeHandle) {
    spawn_join(handle, 1000).await;
}

pub async fn check_pingpong(handle: &RuntimeHandle) {
    pingpong(handle, 1000).await;
}

/// Abort cancels a task that has not yet run and one that is parked, and awaiting either reports `Cancelled`.
pub async fn check_abort(handle: &RuntimeHandle) {
    let unstarted = handle.spawn(pending::<()>());
    unstarted.abort();
    assert_eq!(unstarted.await, Err(JoinError::Cancelled));

    let parked = handle.spawn(pending::<()>());
    sleep_lateness(handle, Duration::from_millis(5)).await;
    parked.abort();
    assert_eq!(parked.await, Err(JoinError::Cancelled));
}

/// A panic is caught and reported as `Panicked`.
pub async fn check_panic(handle: &RuntimeHandle) {
    let task: JoinHandle<()> = handle.spawn(async { panic!("conformance: expected panic") });
    assert_eq!(task.await, Err(JoinError::Panicked));
}

/// Dropping a handle detaches the task, which keeps running.
pub async fn check_detach(handle: &RuntimeHandle) {
    let ran = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&ran);
    drop(handle.spawn(async move { flag.store(true, Ordering::SeqCst) }));
    sleep_lateness(handle, Duration::from_millis(50)).await;
    assert!(ran.load(Ordering::SeqCst), "detached task did not run");
}

/// Dropping a scope cancels the tasks it owns.
pub async fn check_scope_cancels_on_drop(handle: &RuntimeHandle) {
    let scope = handle.scope();
    let task = scope.spawn(pending::<()>());
    drop(scope);
    assert_eq!(task.await, Err(JoinError::Cancelled));
}

/// Cancelling a child scope leaves its parent running; cancelling a parent reaches its children and grandchildren.
pub async fn check_scope_nesting(handle: &RuntimeHandle) {
    let parent = handle.scope();
    let child = parent.child();
    let child_task = child.spawn(pending::<()>());
    let survivor_handle = handle.clone();
    let survivor = parent.spawn(async move {
        // Long enough that a cancel wrongly propagated from the child would be seen at a later poll.
        sleep_lateness(&survivor_handle, Duration::from_millis(5)).await;
        7u8
    });
    drop(child);
    assert_eq!(child_task.await, Err(JoinError::Cancelled));
    assert_eq!(survivor.await, Ok(7));

    let middle = parent.child();
    let grandchild = middle.child();
    let deep = grandchild.spawn(pending::<()>());
    let owned = parent.spawn(pending::<()>());
    parent.cancel();
    assert_eq!(owned.await, Err(JoinError::Cancelled));
    assert_eq!(deep.await, Err(JoinError::Cancelled));
}

/// Token semantics: child cancel stays below; parent cancel reaches down and wakes waiters; a cancelled token
/// resolves at once, as does a child created after cancellation.
pub async fn check_token(handle: &RuntimeHandle) {
    let token = CancellationToken::new();
    assert!(!token.is_cancelled());
    let child = token.child_token();
    let grandchild = child.child_token();
    let sibling = token.child_token();

    child.cancel();
    assert!(child.is_cancelled() && grandchild.is_cancelled());
    assert!(!token.is_cancelled() && !sibling.is_cancelled());

    let waiting = token.clone();
    let waiter = handle.spawn(async move { waiting.cancelled().await });
    token.cancel();
    assert_eq!(waiter.await, Ok(()));
    assert!(sibling.is_cancelled());

    token.cancelled().await;
    token.child_token().cancelled().await;

    // A cancel reaches every level, including below intermediate tokens that were dropped.
    let root = CancellationToken::new();
    let deep = {
        let middle = root.child_token();
        middle.child_token().child_token()
    };
    let kept = root.child_token().child_token();
    root.cancel();
    assert!(deep.is_cancelled() && kept.is_cancelled());
}

/// Bounded mpsc: FIFO and completeness over many messages; back-pressure at capacity; closure once every sender has
/// dropped.
pub async fn check_mpsc(handle: &RuntimeHandle) {
    mpsc_transfer(handle, 10_000, 4).await;

    let (first, rx) = mpsc::channel::<u8>(2);
    let second = first.clone();
    drop(first);
    second
        .send(9)
        .await
        .expect("the channel stays open while a sender remains");
    assert_eq!(rx.recv().await, Some(9));
    drop(second);
    assert_eq!(rx.recv().await, None);

    let (tx, rx) = mpsc::channel::<u8>(1);
    tx.send(1).await.expect("receiver is alive");
    let second_sent = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&second_sent);
    let blocked = handle.spawn(async move {
        tx.send(2).await.expect("receiver is alive");
        flag.store(true, Ordering::SeqCst);
    });
    sleep_lateness(handle, Duration::from_millis(10)).await;
    assert!(
        !second_sent.load(Ordering::SeqCst),
        "send completed into a full channel"
    );
    assert_eq!(rx.recv().await, Some(1));
    blocked.await.expect("blocked sender completes");
    assert!(second_sent.load(Ordering::SeqCst));
    assert_eq!(rx.recv().await, Some(2));
    assert_eq!(rx.recv().await, None);
}

/// The monotonic clock advances across a sleep, and the wall clock reads after the Unix epoch.
pub async fn check_time(handle: &RuntimeHandle) {
    let pause = Duration::from_millis(2);
    let earlier = handle.now();
    sleep_lateness(handle, pause).await;
    assert!(
        handle.now() >= earlier + pause,
        "monotonic clock did not advance across a sleep"
    );
    assert!(
        handle
            .wall_now()
            .duration_since(crate::SystemTime::UNIX_EPOCH)
            .is_ok(),
        "wall clock reads before the Unix epoch"
    );
}

/// Runs every check, in order, on `handle`.
pub async fn run_all(handle: &RuntimeHandle) {
    check_spawn_join(handle).await;
    check_pingpong(handle).await;
    check_abort(handle).await;
    check_panic(handle).await;
    check_detach(handle).await;
    check_scope_cancels_on_drop(handle).await;
    check_scope_nesting(handle).await;
    check_token(handle).await;
    check_mpsc(handle).await;
    check_time(handle).await;
}
