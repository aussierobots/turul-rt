//! Puts a time limit on a future with the handle's `timeout`, and runs work on an interval built from its monotonic clock
//! and `sleep_until`. Code outside a backend reads time only through the handle.

use turul_rt::prelude::*;

#[turul_rt::main(current_thread)]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let handle = RuntimeHandle::current();

    let quick = handle.sleep_until(handle.now() + Duration::from_millis(5));
    assert_eq!(handle.timeout(Duration::from_secs(5), quick).await, Ok(()));

    let slow = handle.sleep_until(handle.now() + Duration::from_secs(60));
    assert_eq!(
        handle.timeout(Duration::from_millis(20), slow).await,
        Err(Elapsed)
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
}
