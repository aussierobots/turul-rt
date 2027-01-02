#![forbid(unsafe_code)]

//! The runtime contract: handles, task scopes, cancellation, time, sync and socket traits, with no tokio dependency.
//! Libraries and backends depend on this crate; applications depend on `turul-rt`, which re-exports it.
//!
//! Backends implement [`Backend`] in their own crates (`turul-rt-tokio` is the tokio one). Every spawned task carries
//! the handle that spawned it, which [`RuntimeHandle::current`] returns while the task runs; outside a task it returns
//! the process default. The functions that take no handle (`spawn`, `sleep`, `timeout`) are `turul-rt`'s.

#[cfg(feature = "conformance")]
pub mod conformance;
pub mod net;
pub mod sync;
pub mod testing;

mod blocking;
mod cancel;
mod class;
mod context;
mod handle;
mod marker;
mod reserve;
mod scope;
mod task;
mod time;

/// The everyday items of the contract, for `use turul_rt_core::prelude::*;`. It names no backend, and holds the same
/// items whatever features are on. The traits a backend or a transport implements are not in it.
pub mod prelude {
    pub use crate::sync::mpsc;
    pub use crate::{
        BoxFuture, CancellationToken, Duration, Elapsed, Instant, JoinError, JoinHandle, MaybeSend,
        MaybeSync, RuntimeHandle, ScopeHandle, SystemTime, TaskScope,
    };
}

#[cfg(not(target_arch = "wasm32"))]
pub use blocking::BlockingPool;
pub use blocking::{BlockingLimits, SpawnBlockingError};
pub use cancel::{CancellationToken, CancelledFuture};
pub use class::{TaskBuilder, TaskClass};
#[cfg(all(feature = "executor", not(any(loom, target_arch = "wasm32"))))]
pub use handle::Lent;
pub use handle::{Backend, EnterGuard, ErasedTask, RuntimeHandle, Sleep};
pub use marker::{BoxFuture, MaybeSend, MaybeSync};
pub use reserve::{Reservation, ReservationsFull};
pub use scope::{ScopeHandle, TaskScope};
pub use task::{JoinError, JoinHandle, PanicPayload};
pub use time::{Duration, Elapsed, Instant, SystemTime};
