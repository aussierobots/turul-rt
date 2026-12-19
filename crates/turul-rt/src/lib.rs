#![forbid(unsafe_code)]

//! `turul-rt`: runtime contract: handles, task scopes, cancellation, time and sync types, with no tokio dependency.
//!
//! Backends implement [`Backend`] in their own crates (`turul-rt-tokio` is the tokio one). Handles are explicit:
//! there is no process-wide default, no free-function facade and no per-task context yet.

pub mod conformance;
pub mod sync;

mod cancel;
mod handle;
mod marker;
mod scope;
mod task;
mod time;

pub use cancel::{CancellationToken, CancelledFuture};
pub use handle::{Backend, ErasedTask, RawTask, RuntimeHandle, Sleep};
pub use marker::{BoxFuture, MaybeSend, MaybeSync};
pub use scope::TaskScope;
pub use task::{JoinError, JoinHandle};
pub use time::{Duration, Instant, SystemTime};
