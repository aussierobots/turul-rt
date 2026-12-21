//! The native backend for turul-rt, on `turul-rt-executor` and `async-io`, with no tokio dependency.
//!
//! [`Runtime`] runs tasks on worker threads (or on the thread that calls [`Runtime::block_on`]) and lends its
//! executor to `turul-rt`, so a spawn allocates once. Timers and sockets come from `async-io`. No unsafe code is
//! needed; the crate forbids it like the others.

#![forbid(unsafe_code)]

use std::future::{Future, poll_fn};
use std::io;
use std::pin::pin;
use std::sync::Arc;
use std::task::Poll;
use std::thread::{self, JoinHandle};

use turul_rt::testing::{TestOptions, TestRuntime};
use turul_rt::{Backend, BoxFuture, ErasedTask, Instant, RuntimeHandle, SystemTime};
use turul_rt_executor::Executor;

pub mod net;

/// The executor behind the backend. Shutdown drops every task it holds, which breaks the cycle through the handles they own.
struct NativeBackend(Arc<Executor>);

impl Backend for NativeBackend {
    // The wrapped form reaches a backend only once its executor has gone, and a stopped backend drops what it is
    // given.
    fn spawn(&self, task: ErasedTask) {
        drop(task);
    }

    fn executor(&self) -> Option<&Executor> {
        Some(&self.0)
    }

    fn sleep_until(&self, deadline: Instant) -> BoxFuture<'static, ()> {
        Box::pin(async move {
            async_io::Timer::at(deadline).await;
        })
    }

    #[allow(clippy::disallowed_methods)]
    fn now(&self) -> Instant {
        Instant::now()
    }

    // Backend crates read the wall clock; clippy.toml forbids it elsewhere.
    #[allow(clippy::disallowed_methods)]
    fn wall_now(&self) -> SystemTime {
        SystemTime::now()
    }
}

/// A native runtime: worker threads that run an executor, or no workers and an executor that runs inside
/// [`Runtime::block_on`].
pub struct Runtime {
    handle: RuntimeHandle,
    executor: Arc<Executor>,
    stop: async_channel::Sender<()>,
    workers: Vec<JoinHandle<()>>,
}

impl Runtime {
    /// A runtime with `workers` threads. Zero workers is the current-thread form.
    #[allow(clippy::disallowed_methods)]
    fn start(workers: usize) -> io::Result<Self> {
        let executor = Arc::new(if workers == 0 {
            Executor::new(1)
        } else {
            Executor::with_local_queues(workers)
        });
        let (stop, stopped) = async_channel::bounded::<()>(1);
        let mut threads = Vec::with_capacity(workers);
        for index in 0..workers {
            let executor = Arc::clone(&executor);
            let stopped = stopped.clone();
            let worker = thread::Builder::new()
                .name(format!("turul-rt-native-{index}"))
                .spawn(move || {
                    async_io::block_on(async move {
                        let mut run = pin!(executor.run());
                        let mut stop = pin!(stopped.recv());
                        poll_fn(|cx| {
                            if stop.as_mut().poll(cx).is_ready() {
                                return Poll::Ready(());
                            }
                            run.as_mut().poll(cx)
                        })
                        .await;
                    });
                })?;
            threads.push(worker);
        }
        Ok(Self {
            handle: RuntimeHandle::new(NativeBackend(Arc::clone(&executor))),
            executor,
            stop,
            workers: threads,
        })
    }

    /// A runtime on `workers` threads (at least one).
    pub fn multi_thread(workers: usize) -> io::Result<Self> {
        Self::start(workers.max(1))
    }

    /// A runtime whose tasks run on the thread that calls [`Runtime::block_on`], while it is blocked there.
    pub fn current_thread() -> io::Result<Self> {
        Self::start(0)
    }

    pub fn handle(&self) -> RuntimeHandle {
        self.handle.clone()
    }

    /// Drives `future` to completion on the calling thread. `RuntimeHandle::current()` returns this runtime's handle
    /// inside it.
    pub fn block_on<F: Future>(&self, future: F) -> F::Output {
        let _entered = self.handle.enter();
        if self.workers.is_empty() {
            let mut run = pin!(self.executor.run());
            let mut future = pin!(future);
            async_io::block_on(poll_fn(|cx| {
                if let Poll::Ready(value) = future.as_mut().poll(cx) {
                    return Poll::Ready(value);
                }
                let _ = run.as_mut().poll(cx);
                Poll::Pending
            }))
        } else {
            async_io::block_on(future)
        }
    }

    /// Stops the workers and drops the executor, which cancels every task still pending.
    pub fn shutdown(&mut self) {
        // Workers stop first, so that no task runs once the executor drops the ones it holds.
        self.stop.close();
        for worker in self.workers.drain(..) {
            // A worker that panicked has already reported it; shutdown must still finish.
            let _ = worker.join();
        }
        self.executor.shutdown();
    }
}

impl Drop for Runtime {
    fn drop(&mut self) {
        self.shutdown();
    }
}

impl TestRuntime for Runtime {
    fn new(options: &TestOptions) -> io::Result<Self> {
        if options.start_paused {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "the native backend has no paused clock",
            ));
        }
        match options.worker_threads {
            Some(workers) => Self::multi_thread(workers),
            None => Self::current_thread(),
        }
    }

    fn block_on<F: Future>(&self, future: F) -> F::Output {
        Self::block_on(self, future)
    }
}
