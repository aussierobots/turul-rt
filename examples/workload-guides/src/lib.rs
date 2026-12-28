//! The Rust code of the guides in `docs/workloads/`, compiled and run as documentation tests.

#[doc = include_str!("../../../docs/workloads/README.md")]
pub mod overview {}

#[doc = include_str!("../../../docs/workloads/balanced.md")]
pub mod balanced {}

#[doc = include_str!("../../../docs/workloads/io-responsive.md")]
pub mod io_responsive {}

#[doc = include_str!("../../../docs/workloads/mixed-compute.md")]
pub mod mixed_compute {}

#[doc = include_str!("../../../docs/workloads/streaming.md")]
pub mod streaming {}

#[doc = include_str!("../../../docs/workloads/overload.md")]
pub mod overload {}

#[doc = include_str!("../../../docs/workloads/cancellation.md")]
pub mod cancellation {}
