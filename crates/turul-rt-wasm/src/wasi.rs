//! The WASI preview 2 backend: `wstd`'s executor runs the tasks and its reactor waits on `wasi:io`. Both exist only
//! inside `block_on`, so what is spawned outside one waits for the next.

use std::cell::{Cell, RefCell};
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;

use turul_rt_core::{Backend, BoxFuture, ErasedTask, Instant, RuntimeHandle, SystemTime};

use crate::tasks::Tasks;

thread_local! {
    /// Whether this thread is inside a `block_on`, of any runtime: the event loop is the thread's.
    static RUNNING: Cell<bool> = const { Cell::new(false) };
}

#[derive(Default)]
struct Shared {
    tasks: Tasks,
    waiting: RefCell<Vec<Pin<Box<dyn Future<Output = ()>>>>>,
}

/// A runtime on WASI. Tasks run while [`Runtime::block_on`] does and are cancelled when its future completes.
pub struct Runtime {
    handle: RuntimeHandle,
    shared: Rc<Shared>,
}

impl Runtime {
    #[must_use]
    pub fn new() -> Self {
        let shared = Rc::new(Shared::default());
        let handle = RuntimeHandle::new(Wasi {
            shared: Rc::clone(&shared),
        });
        Self { handle, shared }
    }

    #[must_use]
    pub fn handle(&self) -> RuntimeHandle {
        self.handle.clone()
    }

    /// Runs `future` to completion with this runtime current, then cancels the tasks still running.
    ///
    /// # Panics
    ///
    /// Panics if called inside another `block_on`, and if `future` waits for something that nothing left running and no
    /// host event can bring about.
    pub fn block_on<F: Future>(&self, future: F) -> F::Output {
        let _entered = self.handle.enter();
        let shared = Rc::clone(&self.shared);
        wstd::runtime::block_on(async move {
            let _running = Running::begin();
            for task in shared.waiting.take() {
                wstd::runtime::spawn(task).detach();
            }
            let output = future.await;
            shared.tasks.cancel();
            output
        })
    }
}

impl Default for Runtime {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for Runtime {
    fn drop(&mut self) {
        self.shared.tasks.close();
        self.shared.waiting.take();
    }
}

struct Running;

impl Running {
    fn begin() -> Self {
        RUNNING.set(true);
        Self
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        RUNNING.set(false);
    }
}

struct Wasi {
    shared: Rc<Shared>,
}

impl Backend for Wasi {
    fn spawn(&self, task: ErasedTask) {
        // A runtime that has gone drops what it is given, which reports it cancelled.
        if self.shared.tasks.is_closed() {
            return;
        }
        let task = self.shared.tasks.bound(task);
        if RUNNING.get() {
            wstd::runtime::spawn(task).detach();
        } else {
            self.shared.waiting.borrow_mut().push(Box::pin(task));
        }
    }

    fn sleep_until(&self, deadline: Instant) -> BoxFuture<'static, ()> {
        Box::pin(async move {
            loop {
                #[allow(clippy::disallowed_methods)]
                let left = deadline.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    return;
                }
                wstd::task::sleep(left.into()).await;
            }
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
