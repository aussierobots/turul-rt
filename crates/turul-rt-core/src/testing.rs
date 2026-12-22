//! What `#[turul_rt::test]` needs from a backend's runtime.

use std::future::Future;
use std::io;

/// How a test's runtime is built. Each field is set by an argument of `#[turul_rt::test]`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct TestOptions {
    /// The monotonic clock starts stopped and moves only when the test advances it, or when every task is idle and
    /// the next timer is due.
    pub start_paused: bool,
    /// The number of worker threads of a multi-threaded runtime, or `None` for a runtime that runs on the test thread.
    pub worker_threads: Option<usize>,
}

/// A runtime a test function can run on.
pub trait TestRuntime: Sized {
    /// Builds a runtime for `options`, or reports why the backend cannot provide one.
    fn new(options: &TestOptions) -> io::Result<Self>;

    /// Drives `future` to completion on the calling thread. `RuntimeHandle::current()` returns this runtime's handle
    /// inside it.
    fn block_on<F: Future>(&self, future: F) -> F::Output;
}
