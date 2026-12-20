//! Runs `retry_with_backoff` on a paused clock: the 1 s, 2 s and 4 s waits cost no real time.

use example_paused_clock_test::retry_with_backoff;
use turul_rt::{Duration, RuntimeHandle};
use turul_rt_tokio::{Runtime, advance};

/// Moves the clock, then lets the tasks that the move released run.
async fn advance_and_settle(by: Duration) {
    advance(by).await;
    advance(Duration::ZERO).await;
}

#[turul_rt::test(runtime = Runtime, start_paused)]
async fn backoff_waits_one_two_then_four_seconds() {
    let handle = RuntimeHandle::current();
    let start = handle.now();
    let result: Result<u32, &str> =
        retry_with_backoff(&handle, 4, |n| if n < 4 { Err("not yet") } else { Ok(n) }).await;
    assert_eq!(result, Ok(4));
    assert!(handle.now() - start >= Duration::from_secs(1 + 2 + 4));
}

#[turul_rt::test(runtime = Runtime, start_paused)]
async fn advancing_the_clock_by_hand_releases_the_next_attempt() {
    let handle = RuntimeHandle::current();
    let attempts = std::sync::Arc::new(std::sync::atomic::AtomicU32::new(0));
    let task = {
        let (handle, attempts) = (handle.clone(), attempts.clone());
        handle.clone().spawn(async move {
            retry_with_backoff(&handle, 3, |n| {
                attempts.store(n, std::sync::atomic::Ordering::SeqCst);
                Err::<(), _>("always fails")
            })
            .await
        })
    };
    // Lets the task make its first attempt before time moves.
    advance(Duration::ZERO).await;
    advance_and_settle(Duration::from_millis(500)).await;
    assert_eq!(
        attempts.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "waiting for the first delay"
    );
    advance_and_settle(Duration::from_millis(600)).await;
    assert_eq!(attempts.load(std::sync::atomic::Ordering::SeqCst), 2);
    advance_and_settle(Duration::from_secs(2)).await;
    assert_eq!(task.await.expect("the task finishes"), Err("always fails"));
    assert_eq!(attempts.load(std::sync::atomic::Ordering::SeqCst), 3);
}
