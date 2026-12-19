//! A backend whose executor allocates the task records: worker threads run an `async_executor::Executor`, and
//! `async-io` supplies the timers.

use std::future::Future;
use std::pin::pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Wake, Waker};
use std::thread::{self, JoinHandle, Thread};

use async_executor::Executor;
use turul_rt::{Backend, BoxFuture, ErasedTask, Instant, RuntimeHandle, SystemTime};

/// Runs `future` on the calling thread.
pub fn block_on<F: Future>(future: F) -> F::Output {
    struct Unpark(Thread);
    impl Wake for Unpark {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }
    }
    let waker = Waker::from(Arc::new(Unpark(thread::current())));
    let mut cx = Context::from_waker(&waker);
    let mut future = pin!(future);
    loop {
        if let Poll::Ready(output) = future.as_mut().poll(&mut cx) {
            return output;
        }
        thread::park();
    }
}

/// The executor behind the backend, which `shutdown` takes away.
type Slot = Mutex<Option<Arc<Executor<'static>>>>;

struct ExecutorBackend(Arc<Slot>);

impl Backend for ExecutorBackend {
    // The wrapped form reaches a backend only once its executor has gone, and a stopped backend drops what it is
    // given.
    fn spawn(&self, task: ErasedTask) {
        drop(task);
    }

    fn executor(&self) -> Option<Arc<Executor<'static>>> {
        self.0.lock().unwrap().clone()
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

    #[allow(clippy::disallowed_methods)]
    fn wall_now(&self) -> SystemTime {
        SystemTime::now()
    }
}

/// A runtime on worker threads.
pub struct Runtime {
    handle: RuntimeHandle,
    slot: Arc<Slot>,
    stop: async_channel::Sender<()>,
    workers: Vec<JoinHandle<()>>,
}

impl Runtime {
    #[allow(clippy::disallowed_methods)]
    pub fn new(workers: usize) -> Self {
        let slot: Arc<Slot> = Arc::new(Mutex::new(Some(Arc::new(Executor::new()))));
        let executor = slot.lock().unwrap().clone().unwrap();
        let (stop, stopped) = async_channel::bounded::<()>(1);
        let workers = (0..workers)
            .map(|_| {
                let executor = Arc::clone(&executor);
                let stopped = stopped.clone();
                thread::spawn(move || {
                    block_on(executor.run(async move {
                        let _ = stopped.recv().await;
                    }));
                })
            })
            .collect();
        Self {
            handle: RuntimeHandle::new(ExecutorBackend(Arc::clone(&slot))),
            slot,
            stop,
            workers,
        }
    }

    pub fn handle(&self) -> RuntimeHandle {
        self.handle.clone()
    }

    pub fn block_on<F: Future>(&self, future: F) -> F::Output {
        let _enter = self.handle.enter();
        block_on(future)
    }

    /// Stops the workers and drops the executor, which cancels every task still pending.
    pub fn shutdown(&mut self) {
        self.slot.lock().unwrap().take();
        self.stop.close();
        for worker in self.workers.drain(..) {
            worker.join().expect("a worker thread panicked");
        }
    }
}

impl Drop for Runtime {
    fn drop(&mut self) {
        self.shutdown();
    }
}
