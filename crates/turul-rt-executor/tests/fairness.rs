//! Work queued behind a task that holds its worker runs on an idle worker.

// The executor under test has no runtime to spawn workers for it, so the tests start their own threads.
#![allow(clippy::disallowed_methods)]

use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::task::{Context, Poll, Wake, Waker};
use std::thread::{self, Thread};
use std::time::{Duration, Instant};

use turul_rt_executor::Executor;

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
