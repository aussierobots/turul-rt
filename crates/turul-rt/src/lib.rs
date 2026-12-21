#![forbid(unsafe_code)]

//! `turul-rt`: runtime contract: handles, task scopes, cancellation, time and sync types, with no tokio dependency.
//!
//! Backends implement [`Backend`] in their own crates (`turul-rt-tokio` is the tokio one). Every spawned task carries
//! the handle that spawned it, which [`RuntimeHandle::current`] returns while the task runs; outside a task it returns
//! the process default. There is no free-function facade yet.

#[cfg(feature = "conformance")]
pub mod conformance;
pub mod sync;
pub mod testing;

mod cancel;
mod context;
mod handle;
mod marker;
mod scope;
mod task;
mod time;

pub use cancel::{CancellationToken, CancelledFuture};
#[cfg(all(feature = "executor", not(any(loom, target_arch = "wasm32"))))]
pub use handle::Lent;
pub use handle::{Backend, EnterGuard, ErasedTask, RuntimeHandle, Sleep};
pub use marker::{BoxFuture, MaybeSend, MaybeSync};
pub use scope::{ScopeHandle, TaskScope};
pub use task::{JoinError, JoinHandle, PanicPayload};
pub use time::{Duration, Elapsed, Instant, SystemTime};
#[cfg(feature = "macros")]
pub use turul_rt_macros::test;
