//! The executor form of a spawn on an executor ticked by hand on one thread: no sockets, no timers and no threads,
//! so the whole file also runs under Miri.

use std::future::{Future, pending};
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Waker};

use async_executor::Executor;
use turul_rt::{
    Backend, BoxFuture, ErasedTask, Instant, JoinError, JoinHandle, RuntimeHandle, SystemTime,
};

/// Lends its executor from a slot that can be emptied, as a backend must (tasks hold the handle, which holds the
/// backend, so a backend that kept the executor for good could never be dropped while a task is pending).
struct Ticked(Arc<Mutex<Option<Arc<Executor<'static>>>>>);

impl Backend for Ticked {
    fn spawn(&self, _task: ErasedTask) {
        unreachable!("an executor backend receives no wrapped task");
    }

    fn executor(&self) -> Option<Arc<Executor<'static>>> {
        self.0.lock().unwrap().clone()
    }

    fn sleep_until(&self, _deadline: Instant) -> BoxFuture<'static, ()> {
        Box::pin(async {})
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

fn runtime() -> (RuntimeHandle, Arc<Executor<'static>>) {
    let executor = Arc::new(Executor::new());
    let slot = Arc::new(Mutex::new(Some(Arc::clone(&executor))));
    (RuntimeHandle::new(Ticked(slot)), executor)
}

/// Runs every task that is ready.
fn tick_all(executor: &Executor<'static>) {
    while executor.try_tick() {}
}

fn poll<T>(join: &mut JoinHandle<T>) -> Poll<Result<T, JoinError>> {
    Pin::new(join).poll(&mut Context::from_waker(Waker::noop()))
}

struct Counted(Arc<AtomicUsize>);

impl Drop for Counted {
    fn drop(&mut self) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

#[test]
fn a_task_runs_and_its_output_is_joined() {
    let (handle, executor) = runtime();
    let mut join = handle.spawn(async { 7 });
    assert!(poll(&mut join).is_pending());
    tick_all(&executor);
    assert!(matches!(poll(&mut join), Poll::Ready(Ok(7))));
}

#[test]
fn a_panic_is_captured_with_its_message() {
    let (handle, executor) = runtime();
    let mut join = handle.spawn(async { panic!("boom") });
    tick_all(&executor);
    let Poll::Ready(Err(error)) = poll(&mut join) else {
        panic!("the task panicked");
    };
    assert!(error.is_panic());
    assert_eq!(error.to_string(), "task panicked: boom");
}

#[test]
fn abort_drops_the_future_and_reports_cancelled() {
    let (handle, executor) = runtime();
    let dropped = Arc::new(AtomicUsize::new(0));
    let guard = Counted(Arc::clone(&dropped));
    let mut join = handle.spawn(async move {
        let _guard = guard;
        pending::<()>().await;
    });
    tick_all(&executor);
    join.abort();
    tick_all(&executor);
    assert_eq!(dropped.load(Ordering::SeqCst), 1);
    assert!(matches!(poll(&mut join), Poll::Ready(Err(error)) if error.is_cancelled()));
}

#[test]
fn aborting_a_finished_task_changes_nothing() {
    let (handle, executor) = runtime();
    let mut join = handle.spawn(async { 5 });
    tick_all(&executor);
    join.abort();
    assert!(join.is_finished());
    assert!(matches!(poll(&mut join), Poll::Ready(Ok(5))));
}

#[test]
fn a_dropped_handle_detaches_and_the_task_still_runs() {
    let (handle, executor) = runtime();
    let ran = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&ran);
    drop(handle.spawn(async move {
        counter.fetch_add(1, Ordering::SeqCst);
    }));
    tick_all(&executor);
    assert_eq!(ran.load(Ordering::SeqCst), 1);
}

#[test]
fn dropping_the_executor_cancels_pending_tasks_and_drops_their_futures() {
    let executor = Arc::new(Executor::new());
    let slot = Arc::new(Mutex::new(Some(Arc::clone(&executor))));
    let handle = RuntimeHandle::new(Ticked(Arc::clone(&slot)));
    let dropped = Arc::new(AtomicUsize::new(0));
    let guard = Counted(Arc::clone(&dropped));
    let mut join = handle.spawn(async move {
        let _guard = guard;
        pending::<()>().await;
    });
    tick_all(&executor);
    // A runtime's shutdown empties the slot; dropping the last reference then cancels what the executor holds.
    let taken = slot.lock().unwrap().take();
    drop(taken);
    drop(executor);
    assert_eq!(dropped.load(Ordering::SeqCst), 1);
    assert!(matches!(poll(&mut join), Poll::Ready(Err(error)) if error.is_cancelled()));
}

#[test]
fn a_task_sees_its_own_handle_and_can_spawn() {
    let (handle, executor) = runtime();
    let mut join = handle.spawn(async { RuntimeHandle::current().spawn(async { 11 }).await });
    for _ in 0..4 {
        tick_all(&executor);
    }
    assert!(matches!(poll(&mut join), Poll::Ready(Ok(Ok(11)))));
}
