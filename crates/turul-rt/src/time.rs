//! Clocks. `Instant` is monotonic and serves deadlines and elapsed time; `SystemTime` is the
//! wall clock and serves values stored or sent elsewhere. Code outside backends reads neither clock directly: it asks
//! the [`RuntimeHandle`](crate::RuntimeHandle).

pub use std::time::Duration;

#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
pub use std::time::{Instant, SystemTime};

// std's clocks panic on wasm32-unknown-unknown, so the same types come from web-time there.
#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
pub use web_time::{Instant, SystemTime};

/// A deadline passed before the future finished.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("deadline elapsed")]
pub struct Elapsed;
