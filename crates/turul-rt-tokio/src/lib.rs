#![forbid(unsafe_code)]

//! The tokio backend for turul-rt, and the only crate that depends on tokio.
//!
//! It maps the turul-rt contract onto tokio's multi-thread and current-thread runtimes. No tokio type is public:
//! [`Runtime`] and the [`RuntimeHandle`] it returns are the surface.

use std::future::Future;
use std::io;
use std::pin::Pin;
use std::task::{Context, Poll};

use turul_rt::{
    Backend, BoxFuture, ErasedTask, Instant, JoinError, RawTask, RuntimeHandle, SystemTime,
};

/// A tokio runtime with the I/O and timer drivers enabled (`enable_all`).
pub struct Runtime {
    inner: tokio::runtime::Runtime,
}

impl Runtime {
    /// A work-stealing runtime with `workers` worker threads.
    pub fn multi_thread(workers: usize) -> io::Result<Self> {
        let mut builder = tokio::runtime::Builder::new_multi_thread();
        builder.worker_threads(workers).enable_all();
        Ok(Self {
            inner: builder.build()?,
        })
    }

    /// A single-threaded runtime, driven by [`Runtime::block_on`].
    pub fn current_thread() -> io::Result<Self> {
        let mut builder = tokio::runtime::Builder::new_current_thread();
        builder.enable_all();
        Ok(Self {
            inner: builder.build()?,
        })
    }

    /// The turul-rt handle for this runtime. Tasks spawned through it stop when this runtime is dropped.
    pub fn handle(&self) -> RuntimeHandle {
        RuntimeHandle::new(TokioBackend {
            handle: self.inner.handle().clone(),
        })
    }

    /// Drives `future` to completion on the calling thread.
    pub fn block_on<F: Future>(&self, future: F) -> F::Output {
        self.inner.block_on(future)
    }
}

struct TokioBackend {
    handle: tokio::runtime::Handle,
}

impl Backend for TokioBackend {
    fn spawn(&self, task: ErasedTask) -> Box<dyn RawTask> {
        Box::new(TokioTask(self.handle.spawn(task)))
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

struct TokioTask(tokio::task::JoinHandle<()>);

impl RawTask for TokioTask {
    fn abort(&self) {
        self.0.abort();
    }

    fn poll_end(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), JoinError>> {
        Pin::new(&mut self.0).poll(cx).map(|result| match result {
            Ok(()) => Ok(()),
            Err(error) if error.is_panic() => Err(JoinError::Panicked),
            Err(_) => Err(JoinError::Cancelled),
        })
    }
}
