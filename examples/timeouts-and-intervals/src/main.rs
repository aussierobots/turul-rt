//! Sleeps, puts a time limit on a future with `timeout`, and runs work on an interval built from the runtime's
//! monotonic clock and `sleep_until`. Code outside a backend reads time only through the runtime.

use turul_rt::prelude::*;

#[turul_rt::main(current_thread)]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let quick = sleep(Duration::from_millis(5));
    assert_eq!(timeout(Duration::from_secs(5), quick).await, Ok(()));

    let slow = sleep(Duration::from_secs(60));
    assert_eq!(timeout(Duration::from_millis(20), slow).await, Err(Elapsed));
    println!("a sleep that outlasted its limit timed out");

    // An interval: tick n happens at start + n * period, so a slow tick does not push the later ones back.
    let period = Duration::from_millis(20);
    let clock = RuntimeHandle::current();
    let start = clock.now();
    for tick in 1..=3u32 {
        sleep_until(start + period * tick).await;
        println!("tick {tick}");
    }
    assert!(clock.now() - start >= period * 3);
    Ok(())
}
