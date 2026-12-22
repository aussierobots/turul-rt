//! What every example imports: the common items of the contract and the runtime the examples run on. That runtime is
//! Turul Native. `--features example-prelude/tokio` runs the same example on Tokio, with no change to its code.

/// `use example_prelude::prelude::*;`
pub mod prelude {
    #[cfg(not(feature = "tokio"))]
    pub use turul_rt_native::Runtime;
    #[cfg(feature = "tokio")]
    pub use turul_rt_tokio::Runtime;

    pub use turul_rt::sync::mpsc;
    pub use turul_rt::{CancellationToken, Duration, RuntimeHandle};
}
