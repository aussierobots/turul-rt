//! turul-rt has no timeout or interval type yet. This builds both from what the handle offers: its monotonic clock
//! and `sleep_until`. Code outside a backend reads time only through the handle.

use std::future::{Future, poll_fn};
use std::pin::pin;
use std::task::Poll;
#[cfg(feature = "native")]
use turul_rt_native as backend;
#[cfg(not(feature = "native"))]
use turul_rt_tokio as backend;

use backend::Runtime;
use turul_rt::{Duration, RuntimeHandle};

/// The future did not finish before the deadline.
#[derive(Debug, PartialEq, Eq)]
struct TimedOut;

/// Waits for `future`, or for `limit` to pass on the handle's clock, whichever comes first.
async fn timeout<F: Future>(
    handle: &RuntimeHandle,
    limit: Duration,
    future: F,
) -> Result<F::Output, TimedOut> {
    let mut future = pin!(future);
    let mut deadline = pin!(handle.sleep_until(handle.now() + limit));
    poll_fn(|cx| {
        if let Poll::Ready(output) = future.as_mut().poll(cx) {
            return Poll::Ready(Ok(output));
        }
        match deadline.as_mut().poll(cx) {
            Poll::Ready(()) => Poll::Ready(Err(TimedOut)),
            Poll::Pending => Poll::Pending,
        }
    })
    .await
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let runtime = Runtime::current_thread()?;
    let handle = runtime.handle();

    runtime.block_on(async {
        let quick = handle.sleep_until(handle.now() + Duration::from_millis(5));
        assert_eq!(
            timeout(&handle, Duration::from_secs(5), quick).await,
            Ok(())
        );

        let slow = handle.sleep_until(handle.now() + Duration::from_secs(60));
        assert_eq!(
            timeout(&handle, Duration::from_millis(20), slow).await,
            Err(TimedOut)
        );
        println!("a sleep that outlasted its limit timed out");

        // An interval: tick n happens at start + n * period, so a slow tick does not push the later ones back.
        let period = Duration::from_millis(20);
        let start = handle.now();
        for tick in 1..=3u32 {
            handle.sleep_until(start + period * tick).await;
            println!("tick {tick}");
        }
        assert!(handle.now() - start >= period * 3);
        Ok(())
    })
}
