//! Which queued work an idle worker runs, under each policy.

// The executor under test has no runtime to spawn workers for it, so the tests start their own threads.
#![allow(clippy::disallowed_methods)]

use std::collections::HashSet;
use std::future::{Future, poll_fn};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::task::{Context, Poll, Wake, Waker};
use std::thread::{self, Thread, ThreadId};
use std::time::{Duration, Instant};

use turul_rt_executor::{Executor, placed_on};

struct Unpark(Thread);

impl Wake for Unpark {
    fn wake(self: Arc<Self>) {
        self.0.unpark();
    }
}

fn block_on<F: Future>(future: F) -> F::Output {
    let mut future = std::pin::pin!(future);
    let waker = Waker::from(Arc::new(Unpark(thread::current())));
    let mut cx = Context::from_waker(&waker);
    loop {
        if let Poll::Ready(value) = future.as_mut().poll(&mut cx) {
            return value;
        }
        thread::park();
    }
}

fn wait_for(flag: &AtomicBool, limit: Duration) -> bool {
    let began = Instant::now();
    while !flag.load(Ordering::Acquire) {
        if began.elapsed() > limit {
            return false;
        }
        thread::sleep(Duration::from_millis(1));
    }
    true
}

/// A task spawns another while the second worker sleeps, then holds its own worker for a long time. The spawned task must
/// run on the idle worker while the first still holds its own.
fn a_task_queued_behind_a_long_task_runs_on_an_idle_worker(executor: Executor) {
    let executor = Arc::new(executor);
    let workers: Vec<_> = (0..2)
        .map(|_| {
            let run = executor.run();
            thread::spawn(move || block_on(run))
        })
        .collect();
    // Let both workers go to sleep.
    thread::sleep(Duration::from_millis(100));
    let started = Arc::new(AtomicBool::new(false));
    let queued_ran = Arc::new(AtomicBool::new(false));
    let release = Arc::new(AtomicBool::new(false));
    let inner = Arc::clone(&executor);
    let task = {
        let (started, queued_ran, release) = (
            Arc::clone(&started),
            Arc::clone(&queued_ran),
            Arc::clone(&release),
        );
        executor.spawn(async move {
            // Long enough for the worker that was woken to take this task to find nothing and sleep again.
            thread::sleep(Duration::from_millis(100));
            let queued_ran = Arc::clone(&queued_ran);
            inner
                .spawn(async move { queued_ran.store(true, Ordering::Release) })
                .detach();
            started.store(true, Ordering::Release);
            // A long poll that does not yield.
            while !release.load(Ordering::Acquire) {
                thread::sleep(Duration::from_millis(1));
            }
        })
    };
    assert!(wait_for(&started, Duration::from_secs(5)));
    let ran = wait_for(&queued_ran, Duration::from_millis(500));
    release.store(true, Ordering::Release);
    block_on(task);
    executor.shutdown();
    for worker in workers {
        worker.join().expect("a worker panicked");
    }
    assert!(
        ran,
        "the task spawned by a long task waited for it while a worker was idle"
    );
}

#[test]
fn shared_queue() {
    a_task_queued_behind_a_long_task_runs_on_an_idle_worker(Executor::new(2));
}

#[test]
fn local_queues() {
    a_task_queued_behind_a_long_task_runs_on_an_idle_worker(Executor::with_local_queues(2));
}

#[test]
fn stealable_slots() {
    a_task_queued_behind_a_long_task_runs_on_an_idle_worker(Executor::with_stealable_slots(2));
}

#[test]
fn queued_handoff() {
    a_task_queued_behind_a_long_task_runs_on_an_idle_worker(Executor::with_queued_handoff(2));
}

/// Starts `count` workers and lets them go to sleep.
fn workers(executor: &Executor, count: usize) -> Vec<thread::JoinHandle<()>> {
    let workers = (0..count)
        .map(|_| {
            let run = executor.run();
            thread::spawn(move || block_on(run))
        })
        .collect();
    thread::sleep(Duration::from_millis(100));
    workers
}

fn stop(executor: &Executor, workers: Vec<thread::JoinHandle<()>>) {
    executor.shutdown();
    for worker in workers {
        worker.join().expect("a worker panicked");
    }
}

/// As many long tasks as workers, queued from outside while every worker sleeps: all of them run at once.
#[test]
fn long_tasks_queued_together_each_reach_a_worker() {
    const WORKERS: usize = 4;
    type Make = fn(usize) -> Executor;
    let makers: [(&str, Make); 4] = [
        ("shared queue", Executor::new),
        ("local queues", Executor::with_local_queues),
        ("stealable slots", Executor::with_stealable_slots),
        ("queued handoff", Executor::with_queued_handoff),
    ];
    for (name, make) in makers {
        for _ in 0..10 {
            let executor = make(WORKERS);
            let threads = workers(&executor, WORKERS);
            let started = Arc::new(AtomicUsize::new(0));
            let release = Arc::new(AtomicBool::new(false));
            let tasks: Vec<_> = (0..WORKERS)
                .map(|_| {
                    let (started, release) = (Arc::clone(&started), Arc::clone(&release));
                    executor.spawn(async move {
                        started.fetch_add(1, Ordering::SeqCst);
                        // A long poll that does not yield.
                        while !release.load(Ordering::Acquire) {
                            thread::sleep(Duration::from_millis(1));
                        }
                    })
                })
                .collect();
            let began = Instant::now();
            while started.load(Ordering::SeqCst) < WORKERS
                && began.elapsed() < Duration::from_secs(2)
            {
                thread::sleep(Duration::from_millis(1));
            }
            let ran = started.load(Ordering::SeqCst);
            release.store(true, Ordering::Release);
            for task in tasks {
                block_on(task);
            }
            stop(&executor, threads);
            assert_eq!(
                ran, WORKERS,
                "{name}: a task waited while a worker was idle"
            );
        }
    }
}

/// The threads that polled a task which yields `times` times.
async fn threads_polled_on(times: usize) -> HashSet<ThreadId> {
    let mut seen = HashSet::new();
    let mut left = times;
    poll_fn(|cx| {
        seen.insert(thread::current().id());
        if left == 0 {
            return Poll::Ready(());
        }
        left -= 1;
        cx.waker().wake_by_ref();
        Poll::Pending
    })
    .await;
    seen
}

/// With owned queues a task stays with the worker it was placed on, and two placed apart run apart.
#[test]
fn an_owned_task_runs_only_on_its_worker() {
    let executor = Executor::with_owned_queues(2);
    let threads = workers(&executor, 2);
    let tasks: Vec<_> = (0..20)
        .map(|index| placed_on(index % 2, || executor.spawn(threads_polled_on(50))))
        .collect();
    let seen: Vec<_> = tasks.into_iter().map(block_on).collect();
    stop(&executor, threads);
    assert!(
        seen.iter().all(|polled_on| polled_on.len() == 1),
        "a task moved"
    );
    let first: HashSet<_> = seen.iter().step_by(2).flatten().collect();
    let second: HashSet<_> = seen.iter().skip(1).step_by(2).flatten().collect();
    assert_eq!((first.len(), second.len()), (1, 1));
    assert_ne!(first, second);
}

/// Holds worker 0 with a long task, queues `waiting` short tasks for it, and reports how many of them ran meanwhile on
/// the other worker.
fn ran_while_the_owner_was_held(executor: Executor, waiting: usize) -> usize {
    let threads = workers(&executor, 2);
    let started = Arc::new(AtomicBool::new(false));
    let release = Arc::new(AtomicBool::new(false));
    let (holding, released) = (Arc::clone(&started), Arc::clone(&release));
    let long = placed_on(0, || {
        executor.spawn(async move {
            holding.store(true, Ordering::Release);
            while !released.load(Ordering::Acquire) {
                thread::sleep(Duration::from_millis(1));
            }
        })
    });
    assert!(wait_for(&started, Duration::from_secs(5)));
    let ran = Arc::new(AtomicUsize::new(0));
    let short: Vec<_> = (0..waiting)
        .map(|_| {
            let ran = Arc::clone(&ran);
            placed_on(0, || {
                executor.spawn(async move {
                    ran.fetch_add(1, Ordering::SeqCst);
                })
            })
        })
        .collect();
    thread::sleep(Duration::from_millis(500));
    let meanwhile = ran.load(Ordering::SeqCst);
    release.store(true, Ordering::Release);
    block_on(long);
    for task in short {
        block_on(task);
    }
    assert_eq!(ran.load(Ordering::SeqCst), waiting);
    stop(&executor, threads);
    meanwhile
}

/// Owned queues keep every task for its worker, however long the worker is held.
#[test]
fn owned_queues_lend_nothing() {
    assert_eq!(
        ran_while_the_owner_was_held(Executor::with_owned_queues(2), 8),
        0
    );
}

/// Lending queues give away what waits beyond one task, and keep a lone one for its worker.
#[test]
fn lending_queues_lend_a_backlog_and_keep_a_single_task() {
    assert_eq!(
        ran_while_the_owner_was_held(Executor::with_lending_queues(2), 8),
        7
    );
    assert_eq!(
        ran_while_the_owner_was_held(Executor::with_lending_queues(2), 1),
        0
    );
}

/// A task that a caller of `try_tick` runs spawns another. A sleeping worker must run it, as it would if the caller were
/// not a worker of the executor at all.
#[test]
fn a_task_spawned_during_a_tick_reaches_a_sleeping_worker() {
    let executor = Arc::new(Executor::with_local_queues(2));
    let run = executor.run();
    let worker = thread::spawn(move || block_on(run));
    thread::sleep(Duration::from_millis(100));
    let ran = Arc::new(AtomicBool::new(false));
    let inner = Arc::clone(&executor);
    let seen = Arc::clone(&ran);
    executor
        .spawn(async move {
            inner
                .spawn(async move { seen.store(true, Ordering::Release) })
                .detach()
        })
        .detach();
    // The worker may take the first task before this thread does, which is the same outcome.
    while !ran.load(Ordering::Acquire) {
        if !executor.try_tick() {
            break;
        }
    }
    let reached = wait_for(&ran, Duration::from_millis(500));
    executor.shutdown();
    worker.join().expect("the worker panicked");
    assert!(reached, "the spawned task never ran while a worker slept");
}

/// A long task that counts itself started and holds its worker until `release`.
fn holding(
    started: &Arc<AtomicUsize>,
    release: &Arc<AtomicBool>,
) -> impl Future<Output = ()> + Send + 'static {
    let (started, release) = (Arc::clone(started), Arc::clone(release));
    async move {
        started.fetch_add(1, Ordering::SeqCst);
        while !release.load(Ordering::Acquire) {
            thread::sleep(Duration::from_millis(1));
        }
    }
}

fn wait_for_count(count: &AtomicUsize, wanted: usize) -> bool {
    let began = Instant::now();
    while count.load(Ordering::SeqCst) < wanted {
        if began.elapsed() > Duration::from_secs(2) {
            return false;
        }
        thread::sleep(Duration::from_millis(1));
    }
    true
}

/// A task queues two long tasks on its own worker and holds it. One wake-up covers both pushes, so the worker that takes
/// the first must hand on the second, which waits in the holder's local queue and not in the shared one.
#[test]
fn long_tasks_queued_on_a_held_worker_each_reach_another() {
    type Make = fn(usize) -> Executor;
    let makers: [(&str, Make); 3] = [
        ("local queues", Executor::with_local_queues),
        ("stealable slots", Executor::with_stealable_slots),
        ("queued handoff", Executor::with_queued_handoff),
    ];
    for (name, make) in makers {
        for _ in 0..10 {
            let executor = Arc::new(make(3));
            let threads = workers(&executor, 3);
            let started = Arc::new(AtomicUsize::new(0));
            let release = Arc::new(AtomicBool::new(false));
            let (inner, count, done) = (
                Arc::clone(&executor),
                Arc::clone(&started),
                Arc::clone(&release),
            );
            let holder = executor.spawn(async move {
                let first = inner.spawn(holding(&count, &done));
                let second = inner.spawn(holding(&count, &done));
                while !done.load(Ordering::Acquire) {
                    thread::sleep(Duration::from_millis(1));
                }
                (first, second)
            });
            let both = wait_for_count(&started, 2);
            release.store(true, Ordering::Release);
            let (first, second) = block_on(holder);
            block_on(first);
            block_on(second);
            stop(&executor, threads);
            assert!(both, "{name}: a queued task waited while a worker was idle");
        }
    }
}

/// Worker 0 is held, and a long task for worker 1 is queued together with a backlog for worker 0. The worker woken for
/// the backlog may be worker 1, which is then held too: it must hand on, so that the third worker borrows.
#[test]
fn a_lending_worker_that_is_held_hands_on_the_backlog() {
    for _ in 0..10 {
        let executor = Executor::with_lending_queues(3);
        let threads = workers(&executor, 3);
        let started = Arc::new(AtomicUsize::new(0));
        let release = Arc::new(AtomicBool::new(false));
        let first = placed_on(0, || executor.spawn(holding(&started, &release)));
        assert!(wait_for_count(&started, 1));
        let second = placed_on(1, || executor.spawn(holding(&started, &release)));
        let ran = Arc::new(AtomicUsize::new(0));
        let short: Vec<_> = (0..2)
            .map(|_| {
                let ran = Arc::clone(&ran);
                placed_on(0, || {
                    executor.spawn(async move {
                        ran.fetch_add(1, Ordering::SeqCst);
                    })
                })
            })
            .collect();
        let lent = wait_for_count(&ran, 1);
        release.store(true, Ordering::Release);
        block_on(first);
        block_on(second);
        for task in short {
            block_on(task);
        }
        stop(&executor, threads);
        assert!(lent, "a backlog waited while a worker was idle");
    }
}
