//! Code that waits on the handle's clock, and a test that runs it without waiting. See `tests/paused_clock.rs`.

use turul_rt_core::{Duration, RuntimeHandle};

/// Calls `attempt` until it succeeds, sleeping 1 s, 2 s, 4 s ... between attempts, up to `attempts` tries.
pub async fn retry_with_backoff<T, E>(
    handle: &RuntimeHandle,
    attempts: u32,
    mut attempt: impl FnMut(u32) -> Result<T, E>,
) -> Result<T, E> {
    let mut delay = Duration::from_secs(1);
    let mut tries = 0;
    loop {
        tries += 1;
        match attempt(tries) {
            Ok(value) => return Ok(value),
            Err(error) if tries >= attempts => return Err(error),
            Err(_) => {
                handle.sleep_until(handle.now() + delay).await;
                delay *= 2;
            }
        }
    }
}
