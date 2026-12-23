#![forbid(unsafe_code)]

//! The WebAssembly backend for `turul-rt-core`. The host owns the event loop on both targets, so there are no worker
//! threads and no scheduler to choose.
//!
//! In a browser (`wasm32-unknown-unknown`) tasks run on the browser's event loop and there is no `block_on`, since the
//! thread cannot block. On WASI preview 2 (`wasm32-wasip2`) they run inside [`Runtime::block_on`].

#![cfg(target_arch = "wasm32")]

mod tasks;

#[cfg(target_os = "unknown")]
mod browser;
#[cfg(target_os = "unknown")]
pub use browser::{Runtime, report_error};

#[cfg(target_env = "p2")]
mod wasi;
#[cfg(target_env = "p2")]
pub use wasi::Runtime;
