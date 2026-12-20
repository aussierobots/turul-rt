//! `cargo run --release -p turul-rt-soak -- SECONDS` (tokio) or with `--no-default-features --features native`.
//! Prints a line every ten seconds and exits non-zero when the run failed.

use std::time::Duration;

use turul_rt_soak::{BACKEND, Fault, failures, run};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let seconds: u64 = std::env::args()
        .nth(1)
        .and_then(|arg| arg.parse().ok())
        .unwrap_or(60);
    let totals = run(
        Duration::from_secs(seconds),
        Duration::from_secs(10),
        Fault::None,
        true,
    );
    let growth = totals
        .growth()
        .map_or_else(|| "unmeasured".to_owned(), |growth| format!("{growth:.3}x"));
    println!(
        "{BACKEND} done: errors={} connect_errors={} live_handlers={} rss_end={:?} KiB growth={growth}",
        totals.errors,
        totals.connect_errors,
        totals.live_handlers,
        totals.rss_kib.last()
    );
    let reasons = failures(&totals);
    if reasons.is_empty() {
        return Ok(());
    }
    Err(format!("the soak failed: {}", reasons.join("; ")).into())
}
