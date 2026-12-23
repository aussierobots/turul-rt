//! Which runtime is current while a task polls and while its future drops. The workers make their runtime current once,
//! and a task carries no handle of its own, so each of these checks a place where that must still hold.

use std::collections::HashSet;
use std::future::{Future, pending, poll_fn};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Waker};
use std::thread::{self, ThreadId};
use std::time::Duration;

use turul_rt_core::{CancellationToken, JoinError, RuntimeHandle};
use turul_rt_native::{Runtime, Scheduler};

/// Far longer than any step takes; a step that exceeds it is stuck.
const STEP_LIMIT: Duration = Duration::from_secs(20);

fn is_current(handle: &RuntimeHandle) -> bool {
    RuntimeHandle::try_current().as_ref() == Some(handle)
}

/// Counts its drops, and notes any in which `expected` was not the current runtime.
#[derive(Clone)]
struct Watch {
    expected: RuntimeHandle,
    drops: Arc<AtomicUsize>,
    wrong: Arc<AtomicBool>,
}

impl Watch {
    fn new(expected: &RuntimeHandle) -> Self {
        Self {
            expected: expected.clone(),
            drops: Arc::default(),
            wrong: Arc::default(),
        }
    }

    fn guard(&self) -> Guard {
        Guard(self.clone())
    }

    fn drops(&self) -> usize {
        self.drops.load(Ordering::SeqCst)
    }

    fn only_ever_right(&self) -> bool {
        !self.wrong.load(Ordering::SeqCst)
    }
}

struct Guard(Watch);

impl Drop for Guard {
    fn drop(&mut self) {
        if !is_current(&self.0.expected) {
            self.0.wrong.store(true, Ordering::SeqCst);
        }
        self.0.drops.fetch_add(1, Ordering::SeqCst);
    }
}

/// Returns `Pending` once, waking itself, so the task is polled again, possibly by another worker.
struct YieldNow(bool);

impl Future for YieldNow {
    type Output = ();

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        if self.0 {
            return Poll::Ready(());
        }
        self.0 = true;
        cx.waker().wake_by_ref();
        Poll::Pending
    }
}

async fn join_all<T>(tasks: Vec<turul_rt_core::JoinHandle<T>>) -> Vec<Result<T, JoinError>> {
    let mut results = Vec::with_capacity(tasks.len());
    for task in tasks {
        results.push(task.await);
    }
    results
}

#[test]
fn every_poll_on_every_worker_sees_the_runtime_and_tasks_migrate() {
    const WORKERS: usize = 6;
    let runtime = Runtime::multi_thread(WORKERS).unwrap();
    let handle = runtime.handle();
    let seen: Arc<Mutex<HashSet<ThreadId>>> = Arc::default();
    let migrated = Arc::new(AtomicUsize::new(0));
    let wrong = Arc::new(AtomicUsize::new(0));
    let tasks: Vec<_> = (0..400)
        .map(|_| {
            let (handle, seen, migrated, wrong) = (
                handle.clone(),
                Arc::clone(&seen),
                Arc::clone(&migrated),
                Arc::clone(&wrong),
            );
            runtime.handle().spawn(async move {
                let first = thread::current().id();
                let mut moved = false;
                for _ in 0..40 {
                    if !is_current(&handle) {
                        wrong.fetch_add(1, Ordering::SeqCst);
                    }
                    seen.lock().unwrap().insert(thread::current().id());
                    moved |= thread::current().id() != first;
                    YieldNow(false).await;
                }
                if moved {
                    migrated.fetch_add(1, Ordering::SeqCst);
                }
            })
        })
        .collect();
    for result in runtime.block_on(join_all(tasks)) {
        result.unwrap();
    }
    assert_eq!(
        wrong.load(Ordering::SeqCst),
        0,
        "a poll saw another runtime"
    );
    assert!(
        seen.lock().unwrap().len() > 1,
        "one worker ran everything, so the others were not exercised"
    );
    match Scheduler::from_env().unwrap() {
        Scheduler::Owned => assert_eq!(
            migrated.load(Ordering::SeqCst),
            0,
            "a task left the worker that owns it"
        ),
        // A task is lent only while a worker is idle, which this test does not arrange.
        Scheduler::OwnedLending => {}
        // Whether a task moves by itself depends on a worker running out of work, so hold one.
        _ => assert!(
            runtime
                .block_on(
                    runtime
                        .handle()
                        .spawn(runs_elsewhere_while_a_worker_is_held(handle))
                )
                .unwrap(),
            "a task queued behind a held worker was not run by another"
        ),
    }
}

/// Waits for a task that wakes this one and then holds its worker in the same poll, and reports whether this one went
/// on to run on another worker, with its runtime current there.
async fn runs_elsewhere_while_a_worker_is_held(handle: RuntimeHandle) -> bool {
    let (send, receive) = async_channel::bounded(1);
    let holder = handle.spawn(async move {
        send.send(thread::current().id()).await.expect("received");
        thread::sleep(Duration::from_millis(100));
    });
    let held = receive.recv().await.expect("sent");
    let elsewhere = thread::current().id() != held && is_current(&handle);
    holder.await.unwrap();
    elsewhere
}

#[test]
fn a_thread_that_is_not_a_worker_has_no_runtime_current() {
    let runtime = Runtime::multi_thread(2).unwrap();
    let outside = runtime.block_on(runtime.handle().spawn(async {
        thread::scope(|scope| scope.spawn(RuntimeHandle::try_current).join().unwrap())
    }));
    assert_eq!(outside.unwrap(), None);
    assert_eq!(RuntimeHandle::try_current(), None);
}

/// A task of one runtime that drives another runtime sees the other inside and its own again afterwards, whichever
/// flavour the inner one is.
fn nested(outer: Runtime, inner: Runtime) {
    let (outer_handle, inner_handle) = (outer.handle(), inner.handle());
    let inner = Arc::new(inner);
    let seen = outer.block_on(outer_handle.clone().spawn({
        let inner = Arc::clone(&inner);
        async move {
            let before = is_current(&outer_handle);
            let inside = inner.block_on({
                let inner_handle = inner_handle.clone();
                async move {
                    let own = is_current(&inner_handle);
                    let spawned = inner_handle
                        .spawn({
                            let inner_handle = inner_handle.clone();
                            async move { is_current(&inner_handle) }
                        })
                        .await
                        .unwrap();
                    own && spawned
                }
            });
            // A task of the outer runtime, spawned meanwhile, still sees the outer one on the worker that runs it.
            let sibling = outer_handle
                .spawn({
                    let outer_handle = outer_handle.clone();
                    async move { is_current(&outer_handle) }
                })
                .await
                .unwrap();
            (before, inside, is_current(&outer_handle), sibling)
        }
    }));
    assert_eq!(seen.unwrap(), (true, true, true, true));
}

#[test]
fn a_task_that_drives_a_multi_thread_runtime_sees_it_inside_and_its_own_after() {
    nested(
        Runtime::multi_thread(2).unwrap(),
        Runtime::multi_thread(2).unwrap(),
    );
}

#[test]
fn a_task_that_drives_a_current_thread_runtime_sees_it_inside_and_its_own_after() {
    nested(
        Runtime::multi_thread(2).unwrap(),
        Runtime::current_thread().unwrap(),
    );
}

#[test]
fn a_current_thread_task_that_drives_a_multi_thread_runtime_sees_each_in_turn() {
    nested(
        Runtime::current_thread().unwrap(),
        Runtime::multi_thread(2).unwrap(),
    );
}

#[test]
fn a_panicking_task_leaves_its_worker_serving_the_runtime() {
    let runtime = Runtime::multi_thread(2).unwrap();
    let handle = runtime.handle();
    let watch = Watch::new(&handle);
    let panicking: Vec<_> = (0..16)
        .map(|_| {
            let guard = watch.guard();
            handle.spawn(async move {
                let _guard = guard;
                YieldNow(false).await;
                panic!("boom");
            })
        })
        .collect();
    for result in runtime.block_on(join_all(panicking)) {
        assert!(result.unwrap_err().is_panic());
    }
    assert_eq!(watch.drops(), 16);
    assert!(
        watch.only_ever_right(),
        "a future dropped by a panic saw another runtime"
    );
    let after: Vec<_> = (0..64)
        .map(|_| {
            let handle = handle.clone();
            runtime.handle().spawn(async move {
                YieldNow(false).await;
                is_current(&handle)
            })
        })
        .collect();
    for result in runtime.block_on(join_all(after)) {
        assert!(
            result.unwrap(),
            "a worker lost its runtime after a task panicked"
        );
    }
}

/// A destructor that panics is contained: shutdown finishes and drops the rest.
#[test]
fn a_panic_in_a_destructor_does_not_stop_shutdown() {
    struct Bomb;
    impl Drop for Bomb {
        fn drop(&mut self) {
            panic!("a destructor panicked");
        }
    }
    let mut runtime = Runtime::multi_thread(1).unwrap();
    let handle = runtime.handle();
    let watch = Watch::new(&handle);
    let tasks: Vec<_> = (0..3)
        .map(|index| {
            let guard = watch.guard();
            handle.spawn(async move {
                let _guard = guard;
                let _bomb = (index == 1).then_some(Bomb);
                pending::<()>().await;
            })
        })
        .collect();
    runtime.block_on(async {
        handle
            .sleep_until(handle.now() + Duration::from_millis(20))
            .await;
    });
    runtime.shutdown();
    assert_eq!(watch.drops(), 3);
    for task in tasks {
        assert!(task.is_finished());
    }
}

/// Shutdown waits for a poll that is running, then drops what remains with the runtime current.
#[test]
fn shutdown_while_a_task_is_polling_waits_for_it_and_drops_the_rest_with_the_runtime() {
    let mut runtime = Runtime::multi_thread(1).unwrap();
    let handle = runtime.handle();
    let watch = Watch::new(&handle);
    let (started_tx, started) = mpsc::channel();
    let (release, released) = mpsc::channel::<()>();
    let running = handle.spawn(async move {
        started_tx.send(()).unwrap();
        // Blocks the only worker in the middle of a poll.
        released.recv_timeout(STEP_LIMIT).unwrap();
        5
    });
    started.recv_timeout(STEP_LIMIT).unwrap();
    let waiting: Vec<_> = (0..4)
        .map(|_| {
            let guard = watch.guard();
            handle.spawn(async move {
                let _guard = guard;
                pending::<()>().await;
            })
        })
        .collect();
    let finished = Arc::new(AtomicBool::new(false));
    thread::scope(|scope| {
        let stopping = scope.spawn(|| {
            runtime.shutdown();
            finished.store(true, Ordering::SeqCst);
        });
        thread::sleep(Duration::from_millis(100));
        assert!(
            !finished.load(Ordering::SeqCst),
            "shutdown returned while a poll was running"
        );
        release.send(()).unwrap();
        stopping.join().unwrap();
    });
    assert_eq!(watch.drops(), 4);
    assert!(watch.only_ever_right());
    assert_eq!(async_io::block_on(running).unwrap(), 5);
    for task in waiting {
        assert!(task.is_finished());
    }
}

/// A waker on another thread, which has a different runtime current, wakes a task while shutdown has yet to reach it.
/// Whichever thread then destroys the task, its future must see its own runtime and not the one the waking thread has.
#[test]
fn a_task_woken_on_another_thread_during_shutdown_is_dropped_with_its_runtime() {
    let mut runtime = Runtime::multi_thread(1).unwrap();
    let other = Runtime::current_thread().unwrap();
    let handle = runtime.handle();
    let watch = Watch::new(&handle);

    // The first task is woken first by shutdown; its destructor holds shutdown at that point until the other thread
    // has woken the second task, which shutdown has not reached yet.
    let (dropping_tx, dropping) = mpsc::channel::<()>();
    let (woken_tx, woken) = mpsc::channel::<()>();
    struct Hold {
        dropping: mpsc::Sender<()>,
        woken: Mutex<mpsc::Receiver<()>>,
    }
    impl Drop for Hold {
        fn drop(&mut self) {
            self.dropping.send(()).unwrap();
            self.woken.lock().unwrap().recv_timeout(STEP_LIMIT).unwrap();
        }
    }
    let hold = Hold {
        dropping: dropping_tx,
        woken: Mutex::new(woken),
    };
    let first = handle.spawn(async move {
        let _hold = hold;
        pending::<()>().await;
    });

    let slot: Arc<Mutex<Option<Waker>>> = Arc::default();
    let second = handle.spawn({
        let (slot, guard) = (Arc::clone(&slot), watch.guard());
        async move {
            let _guard = guard;
            poll_fn(|cx| {
                *slot.lock().unwrap() = Some(cx.waker().clone());
                Poll::<()>::Pending
            })
            .await;
        }
    });
    // Both have been polled once, in this order, so shutdown reaches them in this order.
    runtime.block_on({
        let handle = handle.clone();
        async move {
            handle
                .sleep_until(handle.now() + Duration::from_millis(50))
                .await;
        }
    });
    let waker = slot
        .lock()
        .unwrap()
        .take()
        .expect("the second task was polled");

    let other_handle = other.handle();
    thread::scope(|scope| {
        let foreign = scope.spawn(move || {
            // This thread has another runtime current, as a worker of another runtime has.
            let _entered = other_handle.enter();
            dropping.recv_timeout(STEP_LIMIT).unwrap();
            waker.wake();
            woken_tx.send(()).unwrap();
        });
        runtime.shutdown();
        foreign.join().unwrap();
    });

    assert_eq!(watch.drops(), 1);
    assert!(
        watch.only_ever_right(),
        "the future dropped with another runtime current"
    );
    assert!(first.is_finished() && second.is_finished());
}

/// Runs `body` on a thread of its own, so that a hang fails the test.
#[allow(clippy::disallowed_methods)]
fn finishes(body: impl FnOnce() + Send + 'static) -> bool {
    let (done, finished) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        body();
        done.send(()).expect("the test waits");
    });
    finished.recv_timeout(Duration::from_secs(10)).is_ok()
}

/// A `block_on` inside another on the same current-thread runtime, entered once the outer one has slept.
fn entered_again(scheduler: Scheduler) -> bool {
    finishes(move || {
        let runtime = Arc::new(Runtime::current_thread_with(scheduler).unwrap());
        let inner = Arc::clone(&runtime);
        let handle = runtime.handle();
        runtime.block_on(async move {
            handle
                .sleep_until(handle.now() + Duration::from_millis(5))
                .await;
            inner.block_on(async move {
                let sleeper = handle.clone();
                let task = handle.spawn(async move {
                    sleeper
                        .sleep_until(sleeper.now() + Duration::from_millis(10))
                        .await;
                });
                task.await.unwrap();
            });
        });
    })
}

#[test]
fn a_current_thread_runtime_entered_again_still_runs_its_tasks() {
    assert!(
        entered_again(Scheduler::Borrowed),
        "the inner block_on never finished"
    );
}

#[test]
#[ignore = "the reference executor does not wake the inner block_on"]
fn a_reference_runtime_entered_again_still_runs_its_tasks() {
    assert!(
        entered_again(Scheduler::Reference),
        "the inner block_on never finished"
    );
}

#[test]
fn two_threads_driving_one_current_thread_runtime_do_not_keep_waking_each_other() {
    assert!(finishes(|| {
        let runtime = Runtime::current_thread_with(Scheduler::Borrowed).expect("a runtime");
        let done = CancellationToken::new();
        let wake_ups = || runtime.wake_ups().expect("a first-party scheduler");
        thread::scope(|scope| {
            for _ in 0..2 {
                scope.spawn(|| runtime.block_on(done.cancelled()));
            }
            // Long enough for both to be asleep.
            thread::sleep(Duration::from_millis(100));
            let before = wake_ups();
            for _ in 0..20 {
                drop(runtime.handle().spawn(async {}));
                thread::sleep(Duration::from_millis(5));
            }
            let after = wake_ups();
            done.cancel();
            println!("COUNT {}", after - before);
            assert!(
                after - before <= 80,
                "{} wake-ups for 20 tasks",
                after - before
            );
        });
    }));
}
