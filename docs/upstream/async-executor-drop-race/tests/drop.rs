//! What dropping an executor has to hold to, beyond the race in `src/main.rs`. The first two fail on `async-executor`
//! 1.14.1 because of that race. The last fails on it because its drop does not empty the local queue that a leaked
//! `run` future leaves behind.

#![forbid(unsafe_code)]

use std::cell::Cell;
use std::future::{Future, pending, poll_fn};
use std::hint::spin_loop;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Waker};
use std::thread::{self, ThreadId};
use std::time::Duration;

use async_executor::{Executor, LocalExecutor, Task};

const ROUNDS: usize = 100_000;

/// A second thread that wakes what it is handed, as a reactor or a blocking pool would.
struct Other {
    handed: Arc<Mutex<Option<Waker>>>,
    asked: Arc<AtomicUsize>,
    answered: Arc<AtomicUsize>,
}

impl Other {
    fn start() -> Self {
        let handed: Arc<Mutex<Option<Waker>>> = Arc::default();
        let (asked, answered) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let (theirs, wanted, done) = (handed.clone(), asked.clone(), answered.clone());
        thread::spawn(move || {
            for round in 1.. {
                while wanted.load(SeqCst) < round {
                    spin_loop();
                }
                let Some(waker) = theirs.lock().unwrap().take() else {
                    break;
                };
                waker.wake();
                done.store(round, SeqCst);
            }
        });
        Self {
            handed,
            asked,
            answered,
        }
    }

    /// Runs `here` while the other thread wakes what was handed over, and returns once both have finished.
    fn wake_during(&self, round: usize, here: impl FnOnce()) {
        self.asked.store(round, SeqCst);
        for _ in 0..round % 64 {
            spin_loop();
        }
        here();
        while self.answered.load(SeqCst) < round {
            spin_loop();
        }
    }
}

impl Drop for Other {
    fn drop(&mut self) {
        // With nothing handed over, the next round ends the thread.
        self.handed.lock().unwrap().take();
        self.asked.store(usize::MAX, SeqCst);
    }
}

/// Fails the test, where it would otherwise never return.
fn within(limit: Duration, body: impl FnOnce() + Send + 'static) {
    let (done, finished) = mpsc::channel();
    let body = thread::spawn(move || {
        body();
        done.send(()).unwrap();
    });
    match finished.recv_timeout(limit) {
        Err(mpsc::RecvTimeoutError::Timeout) => panic!("still running after {limit:?}"),
        _ => body.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic)),
    }
}

/// Records the thread it is dropped on. It holds an `Rc`, so a future that holds it cannot leave its thread.
struct DroppedOn(Rc<Cell<Option<ThreadId>>>);

impl Drop for DroppedOn {
    fn drop(&mut self) {
        self.0.set(Some(thread::current().id()));
    }
}

#[test]
fn a_local_future_is_dropped_on_its_own_thread_when_woken_as_its_executor_drops() {
    let other = Other::start();
    let owner = thread::current().id();
    for round in 1..=ROUNDS {
        let executor = LocalExecutor::new();
        let dropped_on: Rc<Cell<Option<ThreadId>>> = Rc::default();
        let guard = DroppedOn(dropped_on.clone());
        let parked = other.handed.clone();
        let task = executor.spawn(poll_fn(move |cx| {
            let _held = &guard;
            *parked.lock().unwrap() = Some(cx.waker().clone());
            Poll::<()>::Pending
        }));
        assert!(executor.try_tick());
        other.wake_during(round, || drop(executor));
        assert_eq!(dropped_on.get(), Some(owner), "round {round}");
        assert!(task.is_finished(), "round {round}");
    }
}

#[test]
fn a_task_woken_as_its_executor_drops_is_destroyed() {
    let other = Other::start();
    for round in 1..=ROUNDS {
        let executor = Executor::new();
        let held = Arc::new(());
        let guard = held.clone();
        let parked = other.handed.clone();
        let task = executor.spawn(poll_fn(move |cx| {
            let _held = &guard;
            *parked.lock().unwrap() = Some(cx.waker().clone());
            Poll::<()>::Pending
        }));
        assert!(executor.try_tick());
        other.wake_during(round, || drop(executor));
        assert_eq!(Arc::strong_count(&held), 1, "round {round}");
        assert!(task.is_finished(), "round {round}");
    }
}

/// The handle and the waker of another task, which a destructor uses.
type Reach = Arc<Mutex<Option<(Task<()>, Waker)>>>;

/// Wakes and cancels another task of the same executor when it is dropped.
struct Reaches(Reach, Arc<AtomicUsize>);

impl Drop for Reaches {
    fn drop(&mut self) {
        self.1.fetch_add(1, SeqCst);
        let other = self.0.lock().unwrap().take();
        if let Some((task, waker)) = other {
            waker.wake();
            drop(task);
        }
    }
}

#[test]
fn destructors_may_wake_and_cancel_tasks_of_the_same_executor() {
    within(Duration::from_secs(10), || {
        let executor = Executor::new();
        let drops = Arc::new(AtomicUsize::new(0));
        let reach: [Reach; 2] = Default::default();
        let wakers: [Arc<Mutex<Option<Waker>>>; 2] = Default::default();
        let tasks = [0, 1].map(|i| {
            // Each one reaches the other.
            let guard = Reaches(reach[1 - i].clone(), drops.clone());
            let own = wakers[i].clone();
            executor.spawn(poll_fn(move |cx| {
                let _held = &guard;
                *own.lock().unwrap() = Some(cx.waker().clone());
                Poll::<()>::Pending
            }))
        });
        while executor.try_tick() {}
        for ((task, waker), slot) in tasks.into_iter().zip(&wakers).zip(&reach) {
            let waker = waker.lock().unwrap().take().expect("polled");
            *slot.lock().unwrap() = Some((task, waker));
        }
        drop(executor);
        assert_eq!(drops.load(SeqCst), 2);
    });
}

/// A `run` future that is leaked leaves its local queue, and the tasks in it, behind. A drop that waits for every task
/// has to empty that queue too, or it never returns.
#[test]
fn a_leaked_run_future_does_not_stop_the_drop_from_returning() {
    const TASKS: usize = 1_000;
    within(Duration::from_secs(10), || {
        let executor = Executor::new();
        let held = Arc::new(());
        for _ in 0..TASKS {
            let guard = held.clone();
            executor
                .spawn(async move {
                    let _held = guard;
                    pending::<()>().await;
                })
                .detach();
        }
        let mut run = Box::pin(executor.run(pending::<()>()));
        assert!(
            run.as_mut()
                .poll(&mut Context::from_waker(Waker::noop()))
                .is_pending()
        );
        std::mem::forget(run);
        drop(executor);
        assert_eq!(Arc::strong_count(&held), 1);
    });
}
