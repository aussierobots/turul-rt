//! The executor form of a spawn on an executor ticked by hand on one thread: no sockets, no timers and no threads,
//! so the whole file also runs under Miri.

use std::future::{Future, pending};
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::task::{Context, Poll, Waker};

use turul_rt_core::{
    Backend, BoxFuture, ErasedTask, Instant, JoinError, JoinHandle, Lent, RuntimeHandle, SystemTime,
};
use turul_rt_executor::Executor;

/// Lends its executor by reference. A pending task holds the handle, which holds the backend, which owns the executor;
/// the executor's shutdown drops every task and so breaks that cycle.
struct Ticked {
    executor: Arc<Executor>,
    scoped: bool,
}

impl Backend for Ticked {
    fn spawn(&self, _task: ErasedTask) {
        unreachable!("an executor backend receives no wrapped task");
    }

    fn executor(&self) -> Option<Lent<'_>> {
        Some(Lent {
            executor: &self.executor,
            scoped: self.scoped,
        })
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

fn runtime(scoped: bool) -> (RuntimeHandle, Arc<Executor>) {
    let executor = Arc::new(Executor::new(1));
    let backend = Ticked {
        executor: Arc::clone(&executor),
        scoped,
    };
    (RuntimeHandle::new(backend), executor)
}

/// Runs every task that is ready, on a thread that has the runtime current as a backend's worker has.
fn tick_all(handle: &RuntimeHandle, executor: &Executor) {
    let _entered = handle.enter();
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

/// Runs every test on a backend whose threads have the runtime current, so a task carries no handle, and on one that
/// cannot promise that, so each task carries its own.
macro_rules! suite {
    ($name:ident, $scoped:expr) => {
        mod $name {
            use super::*;

            const SCOPED: bool = $scoped;

        #[test]
        fn a_task_runs_and_its_output_is_joined() {
            let (handle, executor) = runtime(SCOPED);
            let mut join = handle.spawn(async { 7 });
            assert!(poll(&mut join).is_pending());
            tick_all(&handle, &executor);
            assert!(matches!(poll(&mut join), Poll::Ready(Ok(7))));
        }

        #[test]
        fn a_panic_is_captured_with_its_message() {
            let (handle, executor) = runtime(SCOPED);
            let mut join = handle.spawn(async { panic!("boom") });
            tick_all(&handle, &executor);
            let Poll::Ready(Err(error)) = poll(&mut join) else {
                panic!("the task panicked");
            };
            assert!(error.is_panic());
            assert_eq!(error.to_string(), "task panicked: boom");
        }

        #[test]
        fn abort_drops_the_future_and_reports_cancelled() {
            let (handle, executor) = runtime(SCOPED);
            let dropped = Arc::new(AtomicUsize::new(0));
            let guard = Counted(Arc::clone(&dropped));
            let mut join = handle.spawn(async move {
                let _guard = guard;
                pending::<()>().await;
            });
            tick_all(&handle, &executor);
            join.abort();
            tick_all(&handle, &executor);
            assert_eq!(dropped.load(Ordering::SeqCst), 1);
            assert!(matches!(poll(&mut join), Poll::Ready(Err(error)) if error.is_cancelled()));
        }

        #[test]
        fn aborting_a_finished_task_changes_nothing() {
            let (handle, executor) = runtime(SCOPED);
            let mut join = handle.spawn(async { 5 });
            tick_all(&handle, &executor);
            join.abort();
            assert!(join.is_finished());
            assert!(matches!(poll(&mut join), Poll::Ready(Ok(5))));
        }

        #[test]
        fn a_dropped_handle_detaches_and_the_task_still_runs() {
            let (handle, executor) = runtime(SCOPED);
            let ran = Arc::new(AtomicUsize::new(0));
            let counter = Arc::clone(&ran);
            drop(handle.spawn(async move {
                counter.fetch_add(1, Ordering::SeqCst);
            }));
            tick_all(&handle, &executor);
            assert_eq!(ran.load(Ordering::SeqCst), 1);
        }

        #[test]
        fn shutdown_cancels_pending_tasks_and_drops_their_futures() {
            let (handle, executor) = runtime(SCOPED);
            let dropped = Arc::new(AtomicUsize::new(0));
            let guard = Counted(Arc::clone(&dropped));
            let mut join = handle.spawn(async move {
                let _guard = guard;
                pending::<()>().await;
            });
            tick_all(&handle, &executor);
            executor.shutdown();
            assert_eq!(dropped.load(Ordering::SeqCst), 1);
            assert!(matches!(poll(&mut join), Poll::Ready(Err(error)) if error.is_cancelled()));
        }

        #[test]
        fn a_task_sees_its_own_handle_and_can_spawn() {
            let (handle, executor) = runtime(SCOPED);
            let mut join = handle.spawn(async { RuntimeHandle::current().spawn(async { 11 }).await });
            for _ in 0..4 {
                tick_all(&handle, &executor);
            }
            assert!(matches!(poll(&mut join), Poll::Ready(Ok(Ok(11)))));
        }

        /// Notes whether the runtime it was spawned on is the current one while it drops.
        struct Watch {
            expected: RuntimeHandle,
            drops: Arc<AtomicUsize>,
            wrong: Arc<AtomicBool>,
        }

        impl Drop for Watch {
            fn drop(&mut self) {
                if RuntimeHandle::try_current().as_ref() != Some(&self.expected) {
                    self.wrong.store(true, Ordering::SeqCst);
                }
                self.drops.fetch_add(1, Ordering::SeqCst);
            }
        }

        fn watch(handle: &RuntimeHandle) -> (Watch, Arc<AtomicUsize>, Arc<AtomicBool>) {
            let drops = Arc::new(AtomicUsize::new(0));
            let wrong = Arc::new(AtomicBool::new(false));
            let watch = Watch {
                expected: handle.clone(),
                drops: Arc::clone(&drops),
                wrong: Arc::clone(&wrong),
            };
            (watch, drops, wrong)
        }

        #[test]
        fn shutdown_drops_a_waiting_and_a_queued_future_with_their_runtime_current() {
            let (handle, executor) = runtime(SCOPED);
            let (waiting, waiting_drops, waiting_wrong) = watch(&handle);
            let (queued, queued_drops, queued_wrong) = watch(&handle);
            drop(handle.spawn(async move {
                let _watch = waiting;
                pending::<()>().await;
            }));
            tick_all(&handle, &executor);
            drop(handle.spawn(async move {
                let _watch = queued;
                pending::<()>().await;
            }));
            // No thread has the runtime current here, as when a runtime is shut down from outside it.
            assert_eq!(RuntimeHandle::try_current(), None);
            executor.shutdown();
            assert_eq!(waiting_drops.load(Ordering::SeqCst), 1);
            assert_eq!(queued_drops.load(Ordering::SeqCst), 1);
            assert!(!waiting_wrong.load(Ordering::SeqCst));
            assert!(!queued_wrong.load(Ordering::SeqCst));
        }

        #[test]
        fn a_task_spawned_after_shutdown_drops_its_future_with_its_runtime_current() {
            let (handle, executor) = runtime(SCOPED);
            executor.shutdown();
            let (guard, drops, wrong) = watch(&handle);
            let mut join = handle.spawn(async move {
                let _guard = guard;
            });
            assert_eq!(drops.load(Ordering::SeqCst), 1);
            assert!(!wrong.load(Ordering::SeqCst));
            assert!(matches!(poll(&mut join), Poll::Ready(Err(error)) if error.is_cancelled()));
        }
        }
    };
}

suite!(scoped, true);
suite!(per_task, false);

/// A task destroyed after its runtime is gone sees no runtime, not the runtime of the thread that destroys it.
#[test]
fn a_task_destroyed_after_its_runtime_is_gone_does_not_see_another_runtime() {
    struct Probe(Arc<AtomicBool>);

    impl Drop for Probe {
        fn drop(&mut self) {
            self.0
                .store(RuntimeHandle::try_current().is_some(), Ordering::SeqCst);
        }
    }

    let (handle, executor) = runtime(true);
    let saw_a_runtime = Arc::new(AtomicBool::new(false));
    let probe = Probe(Arc::clone(&saw_a_runtime));
    // Dropping a join handle detaches the task.
    drop(handle.spawn(async move {
        let _probe = probe;
        pending::<()>().await;
    }));
    // The queued task carries no handle, so dropping the last one drops the backend; the executor outlives it here.
    drop(handle);
    let (other, _other_executor) = runtime(true);
    let _entered = other.enter();
    executor.shutdown();
    assert!(
        !saw_a_runtime.load(Ordering::SeqCst),
        "the task saw the runtime of the thread that destroyed it"
    );
}
