//! Which queued work an idle worker runs, under each policy.

// The executor under test has no runtime to spawn workers for it, so the tests start their own threads.
#![allow(clippy::disallowed_methods)]

use std::collections::HashSet;
use std::future::{Future, poll_fn};
use std::pin::{Pin, pin};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Mutex, mpsc};
use std::task::{Context, Poll, Wake, Waker};
use std::thread::{self, Thread, ThreadId};
use std::time::{Duration, Instant};

use turul_rt_executor::{Executor, NextTask, Run, Turn, placed_on};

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

/// The queued hand-off with a next-task slot.
fn with_slot(workers: usize, slot: NextTask) -> Executor {
    Executor::with_queued_handoff(workers).with_next_task_slot(slot)
}

#[test]
fn queued_handoff_with_a_shared_slot() {
    a_task_queued_behind_a_long_task_runs_on_an_idle_worker(with_slot(2, NextTask::Shared));
}

#[test]
fn queued_handoff_with_a_shared_slot_that_takes_the_newest() {
    a_task_queued_behind_a_long_task_runs_on_an_idle_worker(
        with_slot(2, NextTask::Shared).with_newest_in_slot(),
    );
}

/// What a task spawns before it holds its worker: whether each ran while it still held it.
fn ran_while_their_parent_held(
    executor: Executor,
    workers_started: usize,
    spawns: usize,
) -> Vec<bool> {
    let executor = Arc::new(executor);
    let threads = workers(&executor, workers_started);
    let ran: Vec<_> = (0..spawns)
        .map(|_| Arc::new(AtomicBool::new(false)))
        .collect();
    let release = Arc::new(AtomicBool::new(false));
    let spawned = Arc::new(AtomicBool::new(false));
    let inner = Arc::clone(&executor);
    let task = {
        let (ran, release, spawned) = (ran.clone(), Arc::clone(&release), Arc::clone(&spawned));
        executor.spawn(async move {
            // Long enough for a worker woken to take this task to find nothing and sleep again.
            thread::sleep(Duration::from_millis(100));
            for ran in &ran {
                let (ran, release) = (Arc::clone(ran), Arc::clone(&release));
                inner
                    .spawn(async move {
                        ran.store(true, Ordering::Release);
                        // Holds its worker too, so that each needs one of its own.
                        while !release.load(Ordering::Acquire) {
                            thread::sleep(Duration::from_millis(1));
                        }
                    })
                    .detach();
            }
            spawned.store(true, Ordering::Release);
            while !release.load(Ordering::Acquire) {
                thread::sleep(Duration::from_millis(1));
            }
        })
    };
    assert!(wait_for(&spawned, Duration::from_secs(5)));
    // Waited for, not sampled once: an interpreter is slow to bring a woken worker round.
    let found = ran
        .iter()
        .map(|ran| wait_for(ran, Duration::from_secs(2)))
        .collect();
    release.store(true, Ordering::Release);
    block_on(task);
    assert!(ran.iter().all(|ran| wait_for(ran, Duration::from_secs(5))));
    executor.shutdown();
    for thread in threads {
        thread.join().expect("a worker panicked");
    }
    found
}

#[test]
fn each_of_two_spawned_tasks_finds_an_idle_worker() {
    for (name, executor) in [
        ("no slot", Executor::with_queued_handoff(3)),
        ("shared slot", with_slot(3, NextTask::Shared)),
        (
            "shared slot, newest",
            with_slot(3, NextTask::Shared).with_newest_in_slot(),
        ),
    ] {
        assert_eq!(
            ran_while_their_parent_held(executor, 3, 2),
            [true, true],
            "{name}"
        );
    }
}

/// The guarantee a private slot gives up: its task waits for the running poll while another worker sleeps.
#[test]
fn a_task_in_a_private_slot_waits_for_the_running_poll() {
    let executor = with_slot(2, NextTask::Private);
    assert_eq!(ran_while_their_parent_held(executor, 2, 1), [false]);
}

/// With the newest in the slot, the first of two goes on the queue, where the idle worker takes it.
#[test]
fn a_task_displaced_from_a_private_slot_runs_on_an_idle_worker() {
    let executor = with_slot(3, NextTask::Private).with_newest_in_slot();
    assert_eq!(ran_while_their_parent_held(executor, 3, 2), [true, false]);
}

/// A run of its own polled from a task takes over the thread, so what waits in that thread's private slot is given up.
#[test]
fn a_run_entered_from_a_task_gives_up_the_private_slot() {
    let executor = Arc::new(with_slot(2, NextTask::Private));
    let threads = workers(&executor, 2);
    let ran = Arc::new(AtomicBool::new(false));
    let inner = Arc::clone(&executor);
    let task = {
        let ran = Arc::clone(&ran);
        executor.spawn(async move {
            thread::sleep(Duration::from_millis(100));
            let child = Arc::clone(&ran);
            inner
                .spawn(async move { child.store(true, Ordering::Release) })
                .detach();
            inner.run().step_away();
            wait_for(&ran, Duration::from_secs(2))
        })
    };
    assert!(block_on(task));
    executor.shutdown();
    for thread in threads {
        thread.join().expect("a worker panicked");
    }
}

/// The order a nested `block_on` takes: its run steps away, its future is polled, then its run. What the future spawns
/// goes into the outer worker's private slot, and has to leave it before the inner call can wait.
#[test]
fn what_a_nested_run_loop_spawns_leaves_the_outer_private_slot() {
    let executor = Arc::new(with_slot(2, NextTask::Private));
    let threads = workers(&executor, 2);
    let ran = Arc::new(AtomicBool::new(false));
    let inner = Arc::clone(&executor);
    let task = {
        let ran = Arc::clone(&ran);
        executor.spawn(async move {
            thread::sleep(Duration::from_millis(100));
            // The outer call is this worker's own, so the nested one takes the next place among the workers.
            let mut run = pin!(inner.run());
            run.step_away();
            let child = Arc::clone(&ran);
            inner
                .spawn(async move { child.store(true, Ordering::Release) })
                .detach();
            assert!(
                run.as_mut()
                    .poll(&mut Context::from_waker(Waker::noop()))
                    .is_pending()
            );
            wait_for(&ran, Duration::from_secs(2))
        })
    };
    assert!(block_on(task));
    executor.shutdown();
    for thread in threads {
        thread.join().expect("a worker panicked");
    }
}

type Log = Arc<Mutex<Vec<&'static str>>>;

/// An executor of two queues whose turns are one task long, its parent spawned and one poll of one worker made: the
/// parent has run, and what it spawned waits where the worker left it.
fn after_one_task(executor: Executor, names: &[&'static str]) -> (Executor, Pin<Box<Run>>, Log) {
    let executor = executor.with_turns(Turn::Tasks(1), Instant::now);
    let inner = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&inner);
    let children: Vec<_> = names
        .iter()
        .map(|&name| {
            let log = Arc::clone(&log);
            Box::pin(async move { log.lock().unwrap().push(name) })
        })
        .collect();
    let spawner = Arc::new(Mutex::new(Some(children)));
    let executor = Arc::new(executor);
    let parent = {
        let executor = Arc::downgrade(&executor);
        move || async move {
            let executor = executor.upgrade().expect("the executor lives");
            for child in spawner.lock().unwrap().take().expect("polled once") {
                executor.spawn(child).detach();
            }
        }
    };
    executor.spawn(parent()).detach();
    let mut run = Box::pin(executor.run());
    assert!(
        run.as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
            .is_pending()
    );
    let executor = Arc::into_inner(executor).expect("the parent has let go");
    (executor, run, log)
}

/// Runs what a caller that is no worker may run.
fn tick_all(executor: &Executor) {
    while executor.try_tick() {}
}

#[test]
fn only_its_worker_takes_from_a_private_slot() {
    let (executor, _run, log) =
        after_one_task(with_slot(2, NextTask::Private), &["first", "second"]);
    tick_all(&executor);
    assert_eq!(*log.lock().unwrap(), ["second"], "the first keeps the slot");
}

#[test]
fn the_newest_task_takes_the_slot() {
    let executor = with_slot(2, NextTask::Private).with_newest_in_slot();
    let (executor, _run, log) = after_one_task(executor, &["first", "second"]);
    tick_all(&executor);
    assert_eq!(*log.lock().unwrap(), ["first"], "the second took the slot");
}

#[test]
fn stepping_away_gives_up_the_private_slot() {
    let (executor, mut run, log) = after_one_task(with_slot(2, NextTask::Private), &["child"]);
    tick_all(&executor);
    assert!(log.lock().unwrap().is_empty());
    run.step_away();
    tick_all(&executor);
    assert_eq!(*log.lock().unwrap(), ["child"]);
}

#[test]
fn a_dropped_worker_gives_up_the_private_slot() {
    let (executor, run, log) = after_one_task(with_slot(2, NextTask::Private), &["child"]);
    drop(run);
    tick_all(&executor);
    assert_eq!(*log.lock().unwrap(), ["child"]);
}

/// A task that keeps taking the slot lets what waits on the queue run within four takes.
#[test]
fn a_slot_that_stays_full_does_not_hold_the_queue() {
    fn link(executor: Arc<Executor>, log: Arc<Mutex<Vec<u32>>>, at: u32) {
        let inner = Arc::clone(&executor);
        executor
            .spawn(async move {
                log.lock().unwrap().push(at);
                if at < 20 {
                    link(inner, log, at + 1);
                }
            })
            .detach();
    }
    let executor = Arc::new(with_slot(1, NextTask::Private).with_newest_in_slot());
    let log = Arc::new(Mutex::new(Vec::new()));
    let parent = {
        let (executor, log) = (Arc::clone(&executor), Arc::clone(&log));
        async move {
            let waiting = Arc::clone(&log);
            executor
                .spawn(async move { waiting.lock().unwrap().push(0) })
                .detach();
            link(Arc::clone(&executor), log, 1);
        }
    };
    executor.spawn(parent).detach();
    let mut run = pin!(executor.run());
    assert!(
        run.as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
            .is_pending()
    );
    let log = log.lock().unwrap();
    assert_eq!(log.len(), 21);
    let waited = log.iter().position(|&at| at == 0).expect("it ran");
    assert!(
        (1..=4).contains(&waited),
        "it ran after {waited} of the chain"
    );
    executor.shutdown();
}

#[test]
#[should_panic(expected = "slot it cannot take from")]
fn a_private_slot_is_refused_where_every_take_wakes() {
    let _ = Executor::with_local_queues(2).with_next_task_slot(NextTask::Private);
}

fn half_stealing(workers: usize) -> Executor {
    Executor::with_queued_handoff(workers).with_half_stealing()
}

#[test]
fn half_stealing_runs_a_queued_task_on_an_idle_worker() {
    a_task_queued_behind_a_long_task_runs_on_an_idle_worker(half_stealing(2));
}

#[test]
fn half_stealing_does_not_starve_an_outside_task() {
    an_outside_task_runs_while_workers_stay_busy(half_stealing(2));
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

/// A worker wakes two tasks between polls, as when its reactor looks between turns, and the first of them waits for the
/// second. The second must run on the sleeping worker.
fn a_second_task_woken_between_polls_runs_on_an_idle_worker(executor: Executor) {
    let executor = Arc::new(executor);
    let others = workers(&executor, 1);
    let second_ran = Arc::new(AtomicBool::new(false));
    let (wakers, parked) = mpsc::channel();

    // Each task hands its waker out and waits to be woken.
    let woken = |wakers: mpsc::Sender<Waker>| {
        let mut asked = false;
        poll_fn(move |cx| {
            if asked {
                return Poll::Ready(());
            }
            asked = true;
            wakers.send(cx.waker().clone()).expect("the test listens");
            Poll::Pending
        })
    };
    let first = executor.spawn({
        let (waiting, second_ran) = (woken(wakers.clone()), Arc::clone(&second_ran));
        async move {
            waiting.await;
            // A long poll, which ends early only if the second task runs elsewhere.
            wait_for(&second_ran, Duration::from_millis(500))
        }
    });
    let first_waker = parked.recv_timeout(Duration::from_secs(5)).expect("parked");
    let second = executor.spawn({
        let (waiting, second_ran) = (woken(wakers), Arc::clone(&second_ran));
        async move {
            waiting.await;
            second_ran.store(true, Ordering::Release);
        }
    });
    let second_waker = parked.recv_timeout(Duration::from_secs(5)).expect("parked");
    // The worker that polled both goes back to sleep.
    thread::sleep(Duration::from_millis(100));

    let run = executor.run();
    let waker_of_the_worker = thread::spawn(move || {
        let _identity = run.hold_identity();
        first_waker.wake();
        second_waker.wake();
        block_on(run);
    });
    let in_time = block_on(first);
    block_on(second);
    stop(&executor, others);
    waker_of_the_worker.join().expect("a worker panicked");
    assert!(
        in_time,
        "the second task waited for the first while a worker was idle"
    );
}

#[test]
fn woken_between_polls_with_local_queues() {
    a_second_task_woken_between_polls_runs_on_an_idle_worker(Executor::with_local_queues(2));
}

#[test]
fn woken_between_polls_with_queued_handoff() {
    a_second_task_woken_between_polls_runs_on_an_idle_worker(Executor::with_queued_handoff(2));
}

#[test]
fn woken_between_polls_with_selective_wakes() {
    a_second_task_woken_between_polls_runs_on_an_idle_worker(Executor::with_selective_wakes(2));
}

/// As many long tasks as workers, queued from outside while every worker sleeps: all of them run at once.
#[test]
fn long_tasks_queued_together_each_reach_a_worker() {
    const WORKERS: usize = 4;
    type Make = fn(usize) -> Executor;
    let makers: [(&str, Make); 5] = [
        ("half stealing", half_stealing),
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
        // Miri runs a task thousands of times slower.
        if began.elapsed() > Duration::from_secs(if cfg!(miri) { 60 } else { 2 }) {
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
    let makers: [(&str, Make); 4] = [
        ("half stealing", half_stealing),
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

/// A watched executor whose watcher looks every `period`, and how many timers it has asked for.
fn watched(workers: usize, period: Duration) -> (Executor, Arc<AtomicUsize>) {
    let timers = Arc::new(AtomicUsize::new(0));
    let asked = Arc::clone(&timers);
    let executor = Executor::with_watched_queues(workers, period, move |period| {
        asked.fetch_add(1, Ordering::SeqCst);
        async move {
            async_io::Timer::after(period).await;
        }
    });
    (executor, timers)
}

#[test]
#[cfg_attr(miri, ignore = "Miri cannot run the reactor that drives the timer")]
fn watched_queues() {
    a_task_queued_behind_a_long_task_runs_on_an_idle_worker(
        watched(2, Duration::from_millis(10)).0,
    );
}

/// With a watcher in place, a task that queues another and then holds its worker wakes nobody, and the watcher runs the
/// queued task.
#[test]
#[cfg_attr(miri, ignore = "Miri cannot run the reactor that drives the timer")]
fn the_watcher_runs_a_task_queued_without_a_wake_up_behind_a_held_worker() {
    let executor = Arc::new(watched(2, Duration::from_millis(200)).0);
    let workers = workers(&executor, 2);
    let first_ran = Arc::new(AtomicBool::new(false));
    let second_ran = Arc::new(AtomicBool::new(false));
    let inner = Arc::clone(&executor);
    let task = {
        let (first_ran, second_ran) = (Arc::clone(&first_ran), Arc::clone(&second_ran));
        executor.spawn(async move {
            let spawn_flag = |flag: &Arc<AtomicBool>| {
                let flag = Arc::clone(flag);
                inner
                    .spawn(async move { flag.store(true, Ordering::Release) })
                    .detach();
            };
            // Nobody watches yet, so this wakes the other worker, which watches and then runs the task.
            spawn_flag(&first_ran);
            assert!(
                wait_for(&first_ran, Duration::from_secs(2)),
                "a lone task behind a held worker was not run"
            );
            // Time for the worker that ran it to watch again.
            thread::sleep(Duration::from_millis(20));
            let before = inner.wake_ups();
            spawn_flag(&second_ran);
            let woke = inner.wake_ups() - before;
            let ran = wait_for(&second_ran, Duration::from_secs(2));
            (woke, ran)
        })
    };
    let (woke, ran) = block_on(task);
    stop(&executor, workers);
    assert_eq!(woke, 0, "the push woke a worker while one watched");
    assert!(ran, "the watcher never ran the task of the held worker");
}

/// Once nothing is queued or running, the watcher stops asking for timers.
#[test]
#[cfg_attr(miri, ignore = "Miri cannot run the reactor that drives the timer")]
fn an_idle_watched_executor_asks_for_no_timers() {
    let (executor, timers) = watched(2, Duration::from_millis(1));
    let executor = Arc::new(executor);
    let workers = workers(&executor, 2);
    let inner = Arc::clone(&executor);
    block_on(executor.spawn(async move {
        for _ in 0..100 {
            inner.spawn(async {}).await;
        }
    }));
    thread::sleep(Duration::from_millis(100));
    let settled = timers.load(Ordering::SeqCst);
    thread::sleep(Duration::from_millis(200));
    let later = timers.load(Ordering::SeqCst);
    stop(&executor, workers);
    assert!(settled > 0, "no worker ever watched");
    assert_eq!(later, settled, "an idle executor kept its timer running");
}

/// Tasks that keep yielding keep every worker's queue full; a task spawned from outside must run all the same.
fn an_outside_task_runs_while_workers_stay_busy(executor: Executor) {
    let executor = Arc::new(executor);
    let workers = workers(&executor, 2);
    let stop_yielding = Arc::new(AtomicBool::new(false));
    let yielders: Vec<_> = (0..4)
        .map(|_| {
            let stop_yielding = Arc::clone(&stop_yielding);
            executor.spawn(poll_fn(move |cx| {
                if stop_yielding.load(Ordering::Acquire) {
                    return Poll::Ready(());
                }
                cx.waker().wake_by_ref();
                Poll::Pending
            }))
        })
        .collect();
    thread::sleep(Duration::from_millis(50));
    let ran = Arc::new(AtomicBool::new(false));
    let seen = Arc::clone(&ran);
    executor
        .spawn(async move { seen.store(true, Ordering::Release) })
        .detach();
    // A worker looks at the shared queue once in many tasks, and Miri runs a task thousands of times slower.
    let limit = Duration::from_secs(if cfg!(miri) { 60 } else { 2 });
    let reached = wait_for(&ran, limit);
    stop_yielding.store(true, Ordering::Release);
    for yielder in yielders {
        block_on(yielder);
    }
    stop(&executor, workers);
    assert!(
        reached,
        "a task spawned from outside was starved by the workers' own queues"
    );
}

#[test]
fn local_queues_do_not_starve_an_outside_task() {
    an_outside_task_runs_while_workers_stay_busy(Executor::with_local_queues(2));
}

#[test]
fn stealable_slots_do_not_starve_an_outside_task() {
    an_outside_task_runs_while_workers_stay_busy(Executor::with_stealable_slots(2));
}

#[test]
fn queued_handoff_does_not_starve_an_outside_task() {
    an_outside_task_runs_while_workers_stay_busy(Executor::with_queued_handoff(2));
}

#[test]
#[cfg_attr(miri, ignore = "Miri cannot run the reactor that drives the timer")]
fn watched_queues_do_not_starve_an_outside_task() {
    an_outside_task_runs_while_workers_stay_busy(watched(2, Duration::from_millis(1)).0);
}

/// A waker that records that it was used.
struct Woken(AtomicBool);

impl Wake for Woken {
    fn wake(self: Arc<Self>) {
        self.0.store(true, Ordering::SeqCst);
    }
}

/// A timer the test rings by hand.
#[derive(Default)]
struct HandClock {
    rings: AtomicUsize,
    waiting: Mutex<Vec<Waker>>,
}

impl HandClock {
    fn timer(self: &Arc<Self>) -> impl Future<Output = ()> + Send + use<> {
        let clock = Arc::clone(self);
        let made = clock.rings.load(Ordering::SeqCst);
        poll_fn(move |cx| {
            if clock.rings.load(Ordering::SeqCst) > made {
                return Poll::Ready(());
            }
            clock
                .waiting
                .lock()
                .expect("unpoisoned")
                .push(cx.waker().clone());
            Poll::Pending
        })
    }

    fn ring(&self) {
        self.rings.fetch_add(1, Ordering::SeqCst);
        for waker in std::mem::take(&mut *self.waiting.lock().expect("unpoisoned")) {
            waker.wake();
        }
    }
}

/// The watcher finds nothing to watch and gives the watch up, takes a task from the shared queue, and while it runs that
/// task another is queued behind a held worker. No wake-up reaches anyone, the watcher being the only idle worker, so it
/// must take up the watch again before it sleeps.
#[test]
fn a_watch_given_up_is_taken_again_for_a_task_queued_before_the_worker_sleeps() {
    let clock = Arc::new(HandClock::default());
    let timers = Arc::clone(&clock);
    let executor = Arc::new(Executor::with_watched_queues(
        2,
        Duration::from_millis(1),
        move |_| timers.timer(),
    ));
    // This thread drives one worker by hand, so that the order of events is fixed. As a driver would, it polls only
    // when the worker has been woken.
    let woken = Arc::new(Woken(AtomicBool::new(true)));
    let waker = Waker::from(Arc::clone(&woken));
    let mut watcher = std::pin::pin!(executor.run());
    let mut drive = move || {
        if woken.0.swap(false, Ordering::SeqCst) {
            let mut cx = Context::from_waker(&waker);
            assert!(watcher.as_mut().poll(&mut cx).is_pending());
        }
    };
    drive();
    // The other worker registers after it, so it is the one a wake-up takes first.
    let held = executor.run();
    let held = thread::spawn(move || block_on(held));
    thread::sleep(Duration::from_millis(100));

    let release = Arc::new(AtomicBool::new(false));
    let queued_ran = Arc::new(AtomicBool::new(false));
    let (holding, is_holding) = mpsc::channel();
    let (queue_now, queue_asked) = mpsc::channel::<()>();
    let (queued, is_queued) = mpsc::channel();
    let holder = {
        let inner = Arc::clone(&executor);
        let (release, queued_ran) = (Arc::clone(&release), Arc::clone(&queued_ran));
        executor.spawn(async move {
            holding
                .send(thread::current().id())
                .expect("the test waits");
            queue_asked.recv().expect("asked");
            inner
                .spawn(async move { queued_ran.store(true, Ordering::Release) })
                .detach();
            queued.send(()).expect("the test waits");
            while !release.load(Ordering::Acquire) {
                thread::sleep(Duration::from_millis(1));
            }
        })
    };
    let holder_thread = is_holding
        .recv_timeout(Duration::from_secs(2))
        .expect("the other worker took the holding task");
    assert_ne!(holder_thread, thread::current().id());
    // A first look, at which the watcher sees that the other worker has taken a task since it began.
    clock.ring();
    drive();
    // A second look finds nothing to watch; the same poll then takes this task from the shared queue, and it has the
    // other worker queue a task.
    executor
        .spawn(async move {
            queue_now.send(()).expect("the holder waits");
            is_queued.recv().expect("queued");
        })
        .detach();
    clock.ring();
    drive();
    for _ in 0..3 {
        clock.ring();
        drive();
    }
    let ran = queued_ran.load(Ordering::Acquire);
    release.store(true, Ordering::Release);
    block_on(holder);
    executor.shutdown();
    held.join().expect("a worker panicked");
    assert!(
        ran,
        "the queued task waited for the held worker while the other slept"
    );
}

/// With a slot for the next task, a task that yields still goes behind the work that is queued.
#[test]
fn a_task_that_yields_does_not_run_again_ahead_of_queued_work() {
    let executor = Arc::new(Executor::with_stealable_slots(1));
    let order: Arc<Mutex<Vec<&'static str>>> = Arc::default();
    let (spawner, log) = (Arc::clone(&executor), Arc::clone(&order));
    executor
        .spawn(async move {
            // The first takes the slot, the second the queue.
            let yielding = Arc::clone(&log);
            spawner
                .spawn(async move {
                    yielding.lock().unwrap().push("yielding");
                    let mut yielded = false;
                    poll_fn(|cx| {
                        if yielded {
                            return Poll::Ready(());
                        }
                        yielded = true;
                        cx.waker().wake_by_ref();
                        Poll::Pending
                    })
                    .await;
                    yielding.lock().unwrap().push("yielding");
                })
                .detach();
            spawner
                .spawn(async move { log.lock().unwrap().push("queued") })
                .detach();
        })
        .detach();
    let mut run = pin!(executor.run());
    let _ = run.as_mut().poll(&mut Context::from_waker(Waker::noop()));
    assert_eq!(*order.lock().unwrap(), ["yielding", "queued", "yielding"]);
}

/// Two workers are held, each with a lone task queued behind it. The watcher takes one of those tasks and stops
/// watching; the watch that follows takes the other.
#[test]
#[cfg_attr(miri, ignore = "Miri cannot run the reactor that drives the timer")]
fn the_lone_tasks_of_two_held_workers_both_run() {
    let executor = Arc::new(watched(3, Duration::from_millis(50)).0);
    let threads = workers(&executor, 3);
    let release = Arc::new(AtomicBool::new(false));
    let followers = Arc::new(AtomicUsize::new(0));
    let started = Arc::new(AtomicUsize::new(0));
    let holders: Vec<_> = (0..2)
        .map(|holder| {
            let (spawner, followers) = (Arc::clone(&executor), Arc::clone(&followers));
            let hold = holding(&started, &release);
            let task = executor.spawn(async move {
                spawner
                    .spawn(async move {
                        followers.fetch_add(1, Ordering::SeqCst);
                    })
                    .detach();
                hold.await;
            });
            // The second holder is queued once the first holds its worker.
            assert!(
                wait_for_count(&started, holder + 1),
                "a holder did not start"
            );
            task
        })
        .collect();
    let both = wait_for_count(&followers, 2);
    release.store(true, Ordering::Release);
    for task in holders {
        block_on(task);
    }
    stop(&executor, threads);
    assert!(
        both,
        "a task waited for its held worker while another slept"
    );
}

/// Yields `times` times, counting each time it is polled again.
async fn yields(times: usize, ran: Arc<AtomicUsize>) {
    let mut left = times;
    poll_fn(|cx| {
        ran.fetch_add(1, Ordering::SeqCst);
        if left == 0 {
            return Poll::Ready(());
        }
        left -= 1;
        cx.waker().wake_by_ref();
        Poll::Pending
    })
    .await;
}

/// A task with nothing else to share the executor with goes round its own queue without waking the other workers.
#[test]
fn a_lone_task_that_yields_wakes_no_one() {
    let executor = Arc::new(Executor::with_selective_wakes(4));
    let threads = workers(&executor, 4);
    let inner = Arc::clone(&executor);
    let woke = block_on(executor.spawn(async move {
        let before = inner.wake_ups();
        yields(1_000, Arc::default()).await;
        inner.wake_ups() - before
    }));
    stop(&executor, threads);
    // A worker that was still settling may account for one or two.
    assert!(woke <= 4, "{woke} wake-ups for a task that only yields");
}

/// A task that yields keeps running when the worker it is queued on takes a long task instead.
#[test]
fn a_yielding_task_is_taken_over_when_its_worker_is_held() {
    let executor = Arc::new(Executor::with_selective_wakes(2));
    let threads = workers(&executor, 2);
    let stop_yielding = Arc::new(AtomicBool::new(false));
    let ran = Arc::new(AtomicUsize::new(0));
    let yielder = {
        let (stop_yielding, ran) = (Arc::clone(&stop_yielding), Arc::clone(&ran));
        executor.spawn(poll_fn(move |cx| {
            ran.fetch_add(1, Ordering::SeqCst);
            if stop_yielding.load(Ordering::Acquire) {
                return Poll::Ready(());
            }
            cx.waker().wake_by_ref();
            Poll::Pending
        }))
    };
    for _ in 0..20 {
        thread::sleep(Duration::from_millis(5));
        let started = Arc::new(AtomicUsize::new(0));
        let release = Arc::new(AtomicBool::new(false));
        let holder = executor.spawn(holding(&started, &release));
        assert!(wait_for_count(&started, 1), "the holder did not start");
        let before = ran.load(Ordering::SeqCst);
        let moved_on = wait_for_count(&ran, before + 100);
        release.store(true, Ordering::Release);
        block_on(holder);
        assert!(
            moved_on,
            "the yielding task stopped while another worker slept"
        );
    }
    stop_yielding.store(true, Ordering::Release);
    block_on(yielder);
    stop(&executor, threads);
}

#[test]
fn selective_wakes_do_not_starve_an_outside_task() {
    an_outside_task_runs_while_workers_stay_busy(Executor::with_selective_wakes(2));
}

#[test]
fn selective_wakes_run_a_task_queued_behind_a_long_task() {
    a_task_queued_behind_a_long_task_runs_on_an_idle_worker(Executor::with_selective_wakes(2));
}

/// Holds its thread for `time` without yielding.
fn compute(time: Duration) {
    let began = Instant::now();
    while began.elapsed() < time {
        std::hint::spin_loop();
    }
}

async fn yield_once() {
    let mut yielded = false;
    poll_fn(|cx| {
        if yielded {
            return Poll::Ready(());
        }
        yielded = true;
        cx.waker().wake_by_ref();
        Poll::Pending
    })
    .await;
}

/// Tasks queued from outside while every worker's own queue holds tasks that yield run soon, not one in every few dozen
/// turns of those. Counted in slices run by the yielding tasks, so that it does not depend on how fast the machine is.
fn arrivals_are_not_held_behind_yielding_tasks(executor: Executor) {
    let executor = Arc::new(executor);
    const WORKERS: usize = 2;
    const ARRIVALS: usize = 8;
    let workers = workers(&executor, WORKERS);
    let slices = Arc::new(AtomicUsize::new(0));
    let done = Arc::new(AtomicBool::new(false));
    // Spawned by a task, so that they start on a worker's own queue.
    let (spawner, spawning) = (
        Arc::clone(&executor),
        (Arc::clone(&slices), Arc::clone(&done)),
    );
    let yielding = block_on(executor.spawn(async move {
        (0..4 * WORKERS)
            .map(|_| {
                let (slices, done) = (Arc::clone(&spawning.0), Arc::clone(&spawning.1));
                spawner.spawn(async move {
                    while !done.load(Ordering::Acquire) {
                        compute(Duration::from_micros(100));
                        slices.fetch_add(1, Ordering::SeqCst);
                        yield_once().await;
                    }
                })
            })
            .collect::<Vec<_>>()
    }));
    while slices.load(Ordering::SeqCst) < 100 {
        thread::sleep(Duration::from_millis(1));
    }
    let arrivals: Vec<_> = (0..ARRIVALS)
        .map(|_| {
            let slices = Arc::clone(&slices);
            executor.spawn(async move { slices.load(Ordering::SeqCst) })
        })
        .collect();
    // Counted from the last spawn, so that a spawning thread that loses its processor does not add to the figure.
    let before = slices.load(Ordering::SeqCst);
    let last = arrivals.into_iter().map(block_on).max().expect("arrivals");
    done.store(true, Ordering::Release);
    for task in yielding {
        block_on(task);
    }
    stop(&executor, workers);
    let ran = last.saturating_sub(before);
    assert!(
        ran <= 100,
        "{ran} slices of yielding tasks ran before the last arrival"
    );
}

#[test]
fn arrivals_are_not_held_behind_yields_local_queues() {
    arrivals_are_not_held_behind_yielding_tasks(
        Executor::with_local_queues(2).with_yields_admitting_shared(),
    );
}

#[test]
fn arrivals_are_not_held_behind_yields_queued_handoff() {
    arrivals_are_not_held_behind_yielding_tasks(
        Executor::with_queued_handoff(2).with_yields_admitting_shared(),
    );
}

#[test]
fn arrivals_are_not_held_behind_yields_selective_wakes() {
    arrivals_are_not_held_behind_yielding_tasks(
        Executor::with_selective_wakes(2).with_yields_admitting_shared(),
    );
}

#[test]
fn arrivals_are_not_held_behind_yields_stealable_slots() {
    arrivals_are_not_held_behind_yielding_tasks(
        Executor::with_stealable_slots(2).with_yields_admitting_shared(),
    );
}

#[test]
#[cfg_attr(miri, ignore = "Miri cannot run the reactor that drives the timer")]
fn arrivals_are_not_held_behind_yields_watched_queues() {
    let (executor, _timers) = watched(2, Duration::from_millis(1));
    arrivals_are_not_held_behind_yielding_tasks(executor.with_yields_admitting_shared());
}

#[test]
#[ignore = "open: unless asked, a yielding task stays ahead of the shared queue for up to 61 tasks"]
fn arrivals_are_not_held_behind_yields_by_default() {
    arrivals_are_not_held_behind_yielding_tasks(Executor::with_queued_handoff(2));
}
