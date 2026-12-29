//! A backend driven by hand: spawned tasks wait in a list until the test polls them, so a test controls exactly when
//! each poll happens and on which thread.

// Each test file uses a different part of this module.
#![allow(dead_code)]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Wake, Waker};

use turul_rt_core::{Backend, BoxFuture, ErasedTask, Instant, JoinError, JoinHandle, SystemTime};

/// Counts how often its waker is woken.
#[derive(Default)]
pub struct Wakes(AtomicUsize);

impl Wakes {
    pub fn count(&self) -> usize {
        self.0.load(Ordering::SeqCst)
    }
}

impl Wake for Wakes {
    fn wake(self: Arc<Self>) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

#[derive(Default)]
struct State {
    tasks: Mutex<Vec<ErasedTask>>,
    wakes: Arc<Wakes>,
    sleeps: AtomicUsize,
}

/// Cloning shares the task list, so a test keeps one clone to drive the tasks and gives another to a handle.
#[derive(Clone, Default)]
pub struct Manual(Arc<State>);

impl Manual {
    /// Polls every waiting task once and keeps the ones that are still pending.
    pub fn run(&self) {
        let waker = Waker::from(Arc::clone(&self.0.wakes));
        let mut cx = Context::from_waker(&waker);
        let mut tasks = std::mem::take(&mut *self.0.tasks.lock().unwrap());
        tasks.retain_mut(|task| task.as_mut().poll(&mut cx).is_pending());
        self.0.tasks.lock().unwrap().extend(tasks);
    }

    /// Removes the waiting tasks and returns them, so a test can run each on a thread of its own.
    pub fn take_tasks(&self) -> Vec<ErasedTask> {
        std::mem::take(&mut *self.0.tasks.lock().unwrap())
    }

    /// Drops every waiting task, as a runtime does when it shuts down.
    pub fn drop_tasks(&self) {
        self.0.tasks.lock().unwrap().clear();
    }

    /// The sleeps asked of the backend.
    pub fn sleeps(&self) -> usize {
        self.0.sleeps.load(Ordering::SeqCst)
    }

    /// How often a task's waker has been woken, which is how `abort` asks to have a task polled.
    pub fn wakes(&self) -> usize {
        self.0.wakes.count()
    }
}

impl Backend for Manual {
    fn spawn(&self, task: ErasedTask) {
        self.0.tasks.lock().unwrap().push(task);
    }

    fn sleep_until(&self, _deadline: Instant) -> BoxFuture<'static, ()> {
        self.0.sleeps.fetch_add(1, Ordering::SeqCst);
        Box::pin(async {})
    }

    // A backend reads the clocks; clippy.toml forbids it elsewhere.
    #[allow(clippy::disallowed_methods)]
    fn now(&self) -> Instant {
        Instant::now()
    }

    #[allow(clippy::disallowed_methods)]
    fn wall_now(&self) -> SystemTime {
        SystemTime::now()
    }
}

/// Polls a join handle once with a waker that does nothing.
pub fn poll_join<T>(join: &mut JoinHandle<T>) -> Poll<Result<T, JoinError>> {
    let mut cx = Context::from_waker(Waker::noop());
    std::pin::Pin::new(join).poll(&mut cx)
}
