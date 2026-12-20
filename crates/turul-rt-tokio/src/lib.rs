#![forbid(unsafe_code)]

//! The tokio backend for turul-rt, and the only crate that depends on tokio.
//!
//! It maps the turul-rt contract onto tokio's multi-thread and current-thread runtimes. No tokio type is public:
//! [`Runtime`] and the [`RuntimeHandle`] it returns are the surface.

use std::future::Future;
use std::io;

pub mod net;

use turul_rt::testing::{TestOptions, TestRuntime};
use turul_rt::{Backend, BoxFuture, ErasedTask, Instant, RuntimeHandle, SystemTime};

/// A tokio runtime with the I/O and timer drivers enabled (`enable_all`).
pub struct Runtime {
    inner: tokio::runtime::Runtime,
    handle: RuntimeHandle,
}

impl Runtime {
    /// A work-stealing runtime with `workers` worker threads.
    pub fn multi_thread(workers: usize) -> io::Result<Self> {
        let mut builder = tokio::runtime::Builder::new_multi_thread();
        builder.worker_threads(workers).enable_all();
        Ok(Self::new(builder.build()?))
    }

    /// A single-threaded runtime, driven by [`Runtime::block_on`].
    pub fn current_thread() -> io::Result<Self> {
        let mut builder = tokio::runtime::Builder::new_current_thread();
        builder.enable_all();
        Ok(Self::new(builder.build()?))
    }

    fn new(inner: tokio::runtime::Runtime) -> Self {
        let handle = RuntimeHandle::new(TokioBackend {
            handle: inner.handle().clone(),
        });
        Self { inner, handle }
    }

    /// The turul-rt handle for this runtime. Every call returns a clone of the same handle. Tasks spawned through it
    /// stop when this runtime is dropped.
    pub fn handle(&self) -> RuntimeHandle {
        self.handle.clone()
    }

    /// Drives `future` to completion on the calling thread. `RuntimeHandle::current()` returns this runtime's handle
    /// inside it, as it does inside spawned tasks.
    pub fn block_on<F: Future>(&self, future: F) -> F::Output {
        let _entered = self.handle.enter();
        self.inner.block_on(future)
    }
}

impl TestRuntime for Runtime {
    fn new(options: &TestOptions) -> io::Result<Self> {
        let mut builder = match options.worker_threads {
            Some(workers) => {
                let mut builder = tokio::runtime::Builder::new_multi_thread();
                builder.worker_threads(workers);
                builder
            }
            None => tokio::runtime::Builder::new_current_thread(),
        };
        builder.enable_all();
        if options.start_paused {
            Self::pause(&mut builder, options)?;
        }
        Ok(Self::new(builder.build()?))
    }

    fn block_on<F: Future>(&self, future: F) -> F::Output {
        Self::block_on(self, future)
    }
}

impl Runtime {
    #[cfg(feature = "test-util")]
    fn pause(builder: &mut tokio::runtime::Builder, options: &TestOptions) -> io::Result<()> {
        if options.worker_threads.is_some() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "a paused clock needs a runtime that runs on the test thread, so `worker_threads` cannot be set",
            ));
        }
        builder.start_paused(true);
        Ok(())
    }

    #[cfg(not(feature = "test-util"))]
    fn pause(_: &mut tokio::runtime::Builder, _: &TestOptions) -> io::Result<()> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "`start_paused` needs the `test-util` feature of turul-rt-tokio",
        ))
    }
}

/// Moves a paused clock forward by `duration`. Timers that fall due in that span fire, in deadline order, before this
/// returns. Call it inside a runtime that was built with `start_paused`.
#[cfg(feature = "test-util")]
pub async fn advance(duration: turul_rt::Duration) {
    tokio::time::advance(duration).await;
}

struct TokioBackend {
    handle: tokio::runtime::Handle,
}

impl Backend for TokioBackend {
    fn spawn(&self, task: ErasedTask) {
        // The task reports its own result and is aborted through its own handle, so tokio's join handle is not kept.
        drop(self.handle.spawn(task));
    }

    fn sleep_until(&self, deadline: Instant) -> BoxFuture<'static, ()> {
        // A tokio sleep binds to the runtime that is current when it is built, so build it inside this one.
        let _entered = self.handle.enter();
        Box::pin(tokio::time::sleep_until(tokio::time::Instant::from_std(
            deadline,
        )))
    }

    fn now(&self) -> Instant {
        tokio::time::Instant::now().into_std()
    }

    // Backend crates read the wall clock; clippy.toml forbids it elsewhere.
    #[allow(clippy::disallowed_methods)]
    fn wall_now(&self) -> SystemTime {
        SystemTime::now()
    }
}
