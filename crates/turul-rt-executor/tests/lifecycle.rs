//! What happens to tasks when the executor shuts down or is dropped, and that its memory comes back.

// The executor under test has no runtime to spawn workers for it, so the tests start their own threads.
#![allow(clippy::disallowed_methods)]

use std::future::{Future, pending, poll_fn};
use std::pin::Pin;
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Wake, Waker};
use std::thread::{self, Thread};
use std::time::{Duration, Instant};

use turul_rt_executor::{Executor, NextTask};

struct Unpark(Thread);

impl Wake for Unpark {
    fn wake(self: Arc<Self>) {
        self.0.unpark();
    }
}

/// Runs a future on the calling thread without a reactor, so the tests also run under Miri.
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

/// Counts its own drops, so a test can tell how many futures were dropped.
#[derive(Clone, Default)]
struct Drops(Arc<AtomicUsize>);

struct Guard(Drops);

impl Drop for Guard {
    fn drop(&mut self) {
        self.0.0.fetch_add(1, Ordering::SeqCst);
    }
}

impl Drops {
    fn count(&self) -> usize {
        self.0.load(Ordering::SeqCst)
    }

    /// A future that waits for ever and counts its drop.
    fn waiting(&self) -> impl Future<Output = ()> + Send + 'static {
        let guard = Guard(self.clone());
        async move {
            let _guard = guard;
            pending::<()>().await;
        }
    }

    /// A future that finishes at its first poll and counts its drop.
    fn finishing(&self, value: usize) -> impl Future<Output = usize> + Send + 'static {
        let guard = Guard(self.clone());
        async move {
            let _guard = guard;
            value
        }
    }
}

/// Far more links than a thread's stack could follow one inside another.
const CHAIN: usize = if cfg!(miri) { 100 } else { 100_000 };

/// Held by a task's future. Dropping it counts and then does `then`, as a destructor that reaches the executor would.
struct Then<F: FnMut() + Send + 'static>(Drops, F);

impl<F: FnMut() + Send + 'static> Drop for Then<F> {
    fn drop(&mut self) {
        self.0.0.fetch_add(1, Ordering::SeqCst);
        (self.1)();
    }
}

/// Spawns a task whose future, when dropped, spawns the next, `left` times.
fn respawning(executor: Arc<Executor>, drops: Drops, left: usize) {
    let spawner = Arc::clone(&executor);
    let next = drops.clone();
    let then = Then(drops, move || {
        if left > 0 {
            respawning(Arc::clone(&spawner), next.clone(), left - 1);
        }
    });
    executor
        .spawn(async move {
            let _then = then;
            pending::<()>().await;
        })
        .detach();
}

/// Runs `body` in a process of its own, so that a stack that overflows fails one test and not the whole run. `test` is
/// the test's path inside this file.
fn isolated(test: &str, body: impl FnOnce()) {
    if cfg!(miri) || std::env::var_os("TURUL_ISOLATED").is_some() {
        return body();
    }
    let output = Command::new(std::env::current_exe().expect("this test binary"))
        .args([test, "--exact"])
        .env("TURUL_ISOLATED", "1")
        .output()
        .expect("the test runs again");
    let out = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && out.contains("1 passed"),
        "{:?}\n{out}\n{}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
}

/// Returns once `done` holds, or after ten seconds for the caller's assertion to say what does not.
fn eventually(done: impl Fn() -> bool) {
    let mut left = 10_000;
    while !done() && left > 0 {
        std::thread::sleep(std::time::Duration::from_millis(1));
        left -= 1;
    }
}

/// The path of a test of the suite being expanded.
macro_rules! here {
    ($test:literal) => {
        &format!(
            "{}::{}",
            module_path!()
                .split_once("::")
                .expect("a suite is a module")
                .1,
            $test
        )
    };
}

fn tick_all(executor: &Executor) {
    while executor.try_tick() {}
}

/// A watched executor. Miri cannot run the reactor behind the timer, so there its watcher's time is never up.
fn watched(workers: usize) -> Executor {
    use std::time::Duration;
    Executor::with_watched_queues(workers, Duration::from_millis(1), |period| async move {
        if cfg!(miri) {
            std::future::pending::<()>().await;
        }
        async_io::Timer::after(period).await;
    })
}

/// Runs every test below on each way of making an executor: one shared queue, and a queue for each worker with either
/// wake policy.
macro_rules! suite {
    ($name:ident, $make:expr) => {
        mod $name {
            use super::*;

            fn make(workers: usize) -> Executor {
                let make: fn(usize) -> Executor = $make;
                make(workers)
            }

            #[test]
            fn tasks_run_to_completion_and_leave_the_registry() {
                let executor = make(4);
                let drops = Drops::default();
                let tasks: Vec<_> = (0..100)
                    .map(|i| executor.spawn(drops.finishing(i)))
                    .collect();
                tick_all(&executor);
                for (i, task) in tasks.into_iter().enumerate() {
                    assert_eq!(block_on(task), i);
                }
                assert_eq!(drops.count(), 100);
                assert_eq!(executor.registered(), 0);
            }

            #[test]
            fn a_task_that_was_never_polled_is_dropped_at_shutdown() {
                let executor = make(2);
                let drops = Drops::default();
                let tasks: Vec<_> = (0..50).map(|_| executor.spawn(drops.waiting())).collect();
                assert_eq!(drops.count(), 0);
                assert_eq!(executor.registered(), 0, "an unpolled task is not listed");
                drop(executor);
                assert_eq!(drops.count(), 50);
                for task in tasks {
                    assert_eq!(block_on(task.fallible()), None);
                }
            }

            #[test]
            fn a_waiting_task_is_dropped_at_shutdown() {
                let executor = make(3);
                let drops = Drops::default();
                let tasks: Vec<_> = (0..50).map(|_| executor.spawn(drops.waiting())).collect();
                tick_all(&executor);
                assert_eq!(executor.registered(), 50);
                assert_eq!(drops.count(), 0);
                executor.shutdown();
                assert_eq!(drops.count(), 50);
                assert_eq!(executor.registered(), 0);
                for task in tasks {
                    assert_eq!(block_on(task.fallible()), None);
                }
            }

            #[test]
            fn a_detached_task_is_dropped_at_shutdown() {
                let executor = make(2);
                let drops = Drops::default();
                for _ in 0..20 {
                    executor.spawn(drops.waiting()).detach();
                }
                tick_all(&executor);
                drop(executor);
                assert_eq!(drops.count(), 20);
            }

            #[test]
            fn a_cancelled_task_is_dropped_by_the_next_tick_and_leaves_the_registry() {
                let executor = make(2);
                let drops = Drops::default();
                let task = executor.spawn(drops.waiting());
                tick_all(&executor);
                assert_eq!(executor.registered(), 1);
                drop(task);
                tick_all(&executor);
                assert_eq!(drops.count(), 1);
                assert_eq!(executor.registered(), 0);
            }

            /// Each task awaits the one before it, so cancelling one wakes the next.
            #[test]
            fn a_long_chain_of_waiting_tasks_is_dropped_without_recursion() {
                isolated(
                    here!("a_long_chain_of_waiting_tasks_is_dropped_without_recursion"),
                    || {
                        let executor = make(2);
                        let drops = Drops::default();
                        let mut last = executor.spawn(drops.waiting());
                        for _ in 1..CHAIN {
                            let guard = Guard(drops.clone());
                            last = executor.spawn(async move {
                                let _guard = guard;
                                let _ = last.fallible().await;
                                pending::<()>().await;
                            });
                        }
                        last.detach();
                        tick_all(&executor);
                        executor.shutdown();
                        assert_eq!(drops.count(), CHAIN);
                        assert_eq!(executor.registered(), 0);
                    },
                );
            }

            #[test]
            fn destructors_that_spawn_at_shutdown_are_all_dropped_without_recursion() {
                isolated(
                    here!("destructors_that_spawn_at_shutdown_are_all_dropped_without_recursion"),
                    || {
                        let executor = Arc::new(make(2));
                        let drops = Drops::default();
                        respawning(Arc::clone(&executor), drops.clone(), CHAIN - 1);
                        tick_all(&executor);
                        executor.shutdown();
                        assert_eq!(drops.count(), CHAIN);
                        assert_eq!(executor.registered(), 0);
                    },
                );
            }

            #[test]
            fn destructors_that_shut_the_executor_down_again_return() {
                isolated(
                    here!("destructors_that_shut_the_executor_down_again_return"),
                    || {
                        let executor = Arc::new(make(2));
                        let drops = Drops::default();
                        for _ in 0..CHAIN {
                            let again = Arc::clone(&executor);
                            let then = Then(drops.clone(), move || again.shutdown());
                            executor
                                .spawn(async move {
                                    let _then = then;
                                    pending::<()>().await;
                                })
                                .detach();
                        }
                        executor.shutdown();
                        assert_eq!(drops.count(), CHAIN);
                    },
                );
            }

            /// A waker is often woken under the waker's own lock, so a wake-up must not run a destructor.
            #[test]
            fn a_wake_up_runs_no_destructor() {
                let executor = make(1);
                let drops = Drops::default();
                let held: Arc<Mutex<()>> = Arc::default();
                let waker: Arc<Mutex<Option<Waker>>> = Arc::default();
                let inside = Arc::new(AtomicBool::new(false));
                let (lock, wakes) = (Arc::clone(&held), Arc::clone(&waker));
                // Listed first, so shutdown reaches it first: it wakes the other under the lock as it drops.
                let first = Then(drops.clone(), move || {
                    let _held = lock.lock().unwrap();
                    if let Some(waker) = wakes.lock().unwrap().take() {
                        waker.wake();
                    }
                });
                executor
                    .spawn(async move {
                        let _first = first;
                        pending::<()>().await;
                    })
                    .detach();
                let (lock, seen) = (Arc::clone(&held), Arc::clone(&inside));
                let second = Then(drops.clone(), move || {
                    seen.fetch_or(lock.try_lock().is_err(), Ordering::SeqCst);
                });
                let publish = Arc::clone(&waker);
                executor
                    .spawn(async move {
                        let _second = second;
                        poll_fn(|cx| {
                            *publish.lock().unwrap() = Some(cx.waker().clone());
                            Poll::<()>::Pending
                        })
                        .await;
                    })
                    .detach();
                tick_all(&executor);
                executor.shutdown();
                assert_eq!(drops.count(), 2);
                assert!(
                    !inside.load(Ordering::SeqCst),
                    "a task was destroyed inside a wake-up"
                );
            }

            #[test]
            fn wake_ups_from_other_threads_during_shutdown_drop_each_task_once() {
                const TASKS: usize = 64;
                for _ in 0..if cfg!(miri) { 2 } else { 200 } {
                    let executor = make(2);
                    let drops = Drops::default();
                    let wakers: Arc<Mutex<Vec<Waker>>> = Arc::default();
                    let tasks: Vec<_> = (0..TASKS)
                        .map(|_| {
                            let (guard, wakers) = (Guard(drops.clone()), Arc::clone(&wakers));
                            executor.spawn(async move {
                                let _guard = guard;
                                poll_fn(|cx| {
                                    wakers.lock().unwrap().push(cx.waker().clone());
                                    Poll::<()>::Pending
                                })
                                .await;
                            })
                        })
                        .collect();
                    tick_all(&executor);
                    let mut left = std::mem::take(&mut *wakers.lock().unwrap());
                    thread::scope(|scope| {
                        for _ in 0..3 {
                            let some = left.split_off(left.len() - TASKS / 4);
                            scope.spawn(|| some.into_iter().for_each(Waker::wake));
                        }
                        executor.shutdown();
                    });
                    // A task woken as the queues closed is destroyed on another thread, and its handle tells when.
                    for task in tasks {
                        assert_eq!(block_on(task.fallible()), None);
                    }
                    assert_eq!(drops.count(), TASKS);
                }
            }

            #[test]
            fn a_destructor_may_shut_another_executor_down() {
                let first = make(2);
                let second = Arc::new(make(2));
                let drops = Drops::default();
                let tasks: Vec<_> = (0..20).map(|_| second.spawn(drops.waiting())).collect();
                tick_all(&second);
                let (other, seen) = (Arc::clone(&second), drops.clone());
                let dropped_by_then = Arc::new(AtomicUsize::new(0));
                let recorded = Arc::clone(&dropped_by_then);
                let then = Then(Drops::default(), move || {
                    other.shutdown();
                    recorded.store(seen.count(), Ordering::SeqCst);
                });
                first
                    .spawn(async move {
                        let _then = then;
                        pending::<()>().await;
                    })
                    .detach();
                tick_all(&first);
                first.shutdown();
                assert_eq!(dropped_by_then.load(Ordering::SeqCst), 20);
                for task in tasks {
                    assert_eq!(block_on(task.fallible()), None);
                }
            }

            /// Threads that keep spawning must not keep shutdown running.
            #[test]
            fn shutdown_returns_while_other_threads_keep_spawning() {
                // What may queue before shutdown begins, so that what it has to drop is bounded.
                const BEFORE: usize = if cfg!(miri) { 20 } else { 10_000 };
                let executor = make(2);
                let done = AtomicBool::new(false);
                let gave_up = AtomicBool::new(false);
                let spawned = AtomicUsize::new(0);
                let drops = Drops::default();
                thread::scope(|scope| {
                    for _ in 0..4 {
                        scope.spawn(|| {
                            let began = Instant::now();
                            // Spawning stops only once shutdown has returned.
                            while !done.load(Ordering::SeqCst) {
                                // Shutdown destroys a spawn at once, so few are ever left undestroyed. The bound
                                // stops a failing run before it exhausts memory.
                                let left =
                                    spawned.load(Ordering::SeqCst).saturating_sub(drops.count());
                                if began.elapsed() > Duration::from_secs(60) || left > 1_000_000 {
                                    gave_up.store(true, Ordering::SeqCst);
                                    return;
                                }
                                if !executor.is_shut_down()
                                    && spawned.load(Ordering::SeqCst) >= BEFORE
                                {
                                    thread::yield_now();
                                    continue;
                                }
                                spawned.fetch_add(1, Ordering::SeqCst);
                                executor.spawn(drops.waiting()).detach();
                            }
                        });
                    }
                    while spawned.load(Ordering::SeqCst) < 8 {
                        thread::yield_now();
                    }
                    executor.shutdown();
                    done.store(true, Ordering::SeqCst);
                });
                assert!(
                    !gave_up.load(Ordering::SeqCst),
                    "shutdown did not return while the spawning went on"
                );
                // A spawn that raced the closing of the queues is destroyed on another thread.
                eventually(|| drops.count() >= spawned.load(Ordering::SeqCst));
                assert_eq!(drops.count(), spawned.load(Ordering::SeqCst));
                assert_eq!(executor.registered(), 0);
            }

            #[test]
            fn spawning_after_shutdown_drops_the_task_at_once() {
                let executor = make(2);
                executor.shutdown();
                assert!(executor.is_shut_down());
                let drops = Drops::default();
                let task = executor.spawn(drops.waiting());
                assert_eq!(drops.count(), 1);
                assert_eq!(block_on(task.fallible()), None);
                assert!(!executor.try_tick());
            }

            /// A future that hands its waker to `slot` and waits, as a timer or a channel does.
            fn parked(
                slot: &Arc<Mutex<Option<Waker>>>,
                drops: &Drops,
            ) -> impl Future<Output = ()> + Send + 'static {
                let (slot, guard) = (Arc::clone(slot), Guard(drops.clone()));
                async move {
                    let _guard = guard;
                    poll_fn(|cx: &mut Context<'_>| {
                        *slot.lock().unwrap() = Some(cx.waker().clone());
                        Poll::<()>::Pending
                    })
                    .await;
                }
            }

            #[test]
            fn a_waker_kept_elsewhere_does_not_hold_the_executor_or_the_future_after_shutdown() {
                let executor = make(2);
                let state = executor.watch();
                let slot = Arc::new(Mutex::new(None));
                let drops = Drops::default();
                executor.spawn(parked(&slot, &drops)).detach();
                tick_all(&executor);
                assert_eq!(drops.count(), 0);
                drop(executor);
                assert_eq!(drops.count(), 1, "the future is dropped by shutdown");
                // The kept waker still holds the task's memory and, through it, the state.
                assert_eq!(state.strong_count(), 1);
                let waker = slot.lock().unwrap().take().expect("the waker was kept");
                waker.wake();
                assert_eq!(
                    state.strong_count(),
                    0,
                    "waking a task of a shut-down executor frees it"
                );
            }

            #[test]
            fn the_state_is_freed_when_the_executor_and_every_task_are_gone() {
                for _ in 0..200 {
                    let executor = make(4);
                    let state = executor.watch();
                    let drops = Drops::default();
                    let handles: Vec<_> = (0..100)
                        .map(|i| {
                            if i % 2 == 0 {
                                executor.spawn(drops.waiting())
                            } else {
                                let finishing = drops.finishing(i);
                                executor.spawn(async move {
                                    finishing.await;
                                })
                            }
                        })
                        .collect();
                    for _ in 0..50 {
                        executor.try_tick();
                    }
                    drop(executor);
                    assert_eq!(drops.count(), 100);
                    drop(handles);
                    assert_eq!(state.strong_count(), 0);
                }
            }

            #[test]
            fn the_last_handle_can_drop_inside_a_task_that_shutdown_drops() {
                struct Inside(Option<Arc<Executor>>);

                impl Drop for Inside {
                    fn drop(&mut self) {
                        drop(self.0.take());
                    }
                }

                let executor = Arc::new(make(2));
                let state = executor.watch();
                let held = Inside(Some(Arc::clone(&executor)));
                executor
                    .spawn(async move {
                        let _held = held;
                        pending::<()>().await;
                    })
                    .detach();
                tick_all(&executor);
                // The task owns the second handle. Shutdown drops the task, whose drop releases that handle, so the last
                // handle outside the test drops inside shutdown's own wake.
                executor.shutdown();
                drop(executor);
                assert_eq!(state.strong_count(), 0);
            }

            #[test]
            fn a_task_that_first_polls_during_shutdown_is_dropped() {
                // The task shuts the executor down in its own first poll, then waits: it is listed after the shards close.
                let executor = Arc::new(make(2));
                let drops = Drops::default();
                let inner = Arc::clone(&executor);
                let guard = Guard(drops.clone());
                executor
                    .spawn(async move {
                        let _guard = guard;
                        inner.shutdown();
                        pending::<()>().await;
                    })
                    .detach();
                tick_all(&executor);
                assert_eq!(drops.count(), 1);
                assert_eq!(executor.registered(), 0);
            }

            #[test]
            fn workers_run_tasks_and_stop_when_the_executor_is_dropped() {
                if cfg!(miri) {
                    return;
                }
                let executor = make(4);
                let state = executor.watch();
                let workers: Vec<_> = (0..4)
                    .map(|_| {
                        let run = executor.run();
                        std::thread::spawn(move || block_on(run))
                    })
                    .collect();
                let drops = Drops::default();
                let total = 2_000;
                let tasks: Vec<_> = (0..total)
                    .map(|i| executor.spawn(drops.finishing(i)))
                    .collect();
                let sum: usize = tasks.into_iter().map(block_on).sum();
                assert_eq!(sum, total * (total - 1) / 2);
                for _ in 0..100 {
                    executor.spawn(drops.waiting()).detach();
                }
                drop(executor);
                for worker in workers {
                    worker.join().expect("a worker stops without panicking");
                }
                assert_eq!(drops.count(), total + 100);
                assert_eq!(state.strong_count(), 0);
            }

            #[test]
            fn shutdown_races_with_spawning_cancelling_and_waking() {
                if cfg!(miri) {
                    return;
                }
                for round in 0..30 {
                    let executor = Arc::new(make(4));
                    let state = executor.watch();
                    let workers: Vec<_> = (0..3)
                        .map(|_| {
                            let run = executor.run();
                            std::thread::spawn(move || block_on(run))
                        })
                        .collect();
                    let drops = Drops::default();
                    let spawned = Arc::new(AtomicUsize::new(0));
                    let stop = Arc::new(AtomicBool::new(false));
                    let slots: Arc<Mutex<Vec<Waker>>> = Arc::default();
                    let spawners: Vec<_> = (0..3)
                        .map(|id| {
                            let (executor, drops, spawned, stop, slots) = (
                                Arc::clone(&executor),
                                drops.clone(),
                                Arc::clone(&spawned),
                                Arc::clone(&stop),
                                Arc::clone(&slots),
                            );
                            std::thread::spawn(move || {
                                let mut handles = Vec::new();
                                let mut index = 0usize;
                                // Capped, so that an executor that stopped keeping up could not take the machine's memory.
                                while !stop.load(Ordering::Relaxed) && index < 100_000 {
                                    index += 1;
                                    spawned.fetch_add(1, Ordering::SeqCst);
                                    let task = match (index + id) % 4 {
                                        0 => executor.spawn(drops.waiting()),
                                        1 => {
                                            let finishing = drops.finishing(index);
                                            executor.spawn(async move {
                                                finishing.await;
                                            })
                                        }
                                        2 => {
                                            let guard = Guard(drops.clone());
                                            let slots = Arc::clone(&slots);
                                            executor.spawn(async move {
                                                let _guard = guard;
                                                poll_fn(|cx: &mut Context<'_>| {
                                                    slots.lock().unwrap().push(cx.waker().clone());
                                                    Poll::<()>::Pending
                                                })
                                                .await;
                                            })
                                        }
                                        _ => {
                                            let guard = Guard(drops.clone());
                                            executor.spawn(async move {
                                                let _guard = guard;
                                                let mut left = 5;
                                                poll_fn(|cx: &mut Context<'_>| {
                                                    left -= 1;
                                                    cx.waker().wake_by_ref();
                                                    if left == 0 {
                                                        Poll::Ready(())
                                                    } else {
                                                        Poll::Pending
                                                    }
                                                })
                                                .await;
                                            })
                                        }
                                    };
                                    if index.is_multiple_of(3) {
                                        drop(task);
                                    } else if index % 3 == 1 {
                                        task.detach();
                                    } else {
                                        handles.push(task);
                                    }
                                    if index.is_multiple_of(64) {
                                        for waker in slots.lock().unwrap().drain(..) {
                                            waker.wake();
                                        }
                                    }
                                }
                                drop(handles);
                            })
                        })
                        .collect();
                    std::thread::sleep(std::time::Duration::from_millis(5 + round % 7));
                    executor.shutdown();
                    stop.store(true, Ordering::Relaxed);
                    for spawner in spawners {
                        spawner.join().expect("a spawner stops without panicking");
                    }
                    drop(executor);
                    for worker in workers {
                        worker.join().expect("a worker stops without panicking");
                    }
                    for waker in slots.lock().unwrap().drain(..) {
                        waker.wake();
                    }
                    // A task woken as the queues closed is destroyed on another thread.
                    eventually(|| drops.count() >= spawned.load(Ordering::SeqCst));
                    assert_eq!(
                        drops.count(),
                        spawned.load(Ordering::SeqCst),
                        "every future is dropped exactly once (round {round})"
                    );
                    eventually(|| state.strong_count() == 0);
                    assert_eq!(
                        state.strong_count(),
                        0,
                        "the state is freed (round {round})"
                    );
                }
            }

            #[test]
            fn a_registered_task_that_a_foreign_thread_wakes_is_run_by_a_worker() {
                if cfg!(miri) {
                    return;
                }
                // A worker for each queue, so that an owned one is served whichever the task falls to.
                let executor = make(2);
                let workers: Vec<_> = (0..2)
                    .map(|_| {
                        let run = executor.run();
                        std::thread::spawn(move || block_on(run))
                    })
                    .collect();
                let slot = Arc::new(Mutex::new(None));
                let done = Arc::new(AtomicBool::new(false));
                let (kept, flag) = (Arc::clone(&slot), Arc::clone(&done));
                let task = executor.spawn(async move {
                    let mut first = true;
                    poll_fn(|cx: &mut Context<'_>| {
                        if first {
                            first = false;
                            *kept.lock().unwrap() = Some(cx.waker().clone());
                            Poll::Pending
                        } else {
                            Poll::Ready(())
                        }
                    })
                    .await;
                    flag.store(true, Ordering::SeqCst);
                });
                let waker = loop {
                    if let Some(waker) = slot.lock().unwrap().take() {
                        break waker;
                    }
                    std::thread::yield_now();
                };
                waker.wake();
                block_on(task);
                assert!(done.load(Ordering::SeqCst));
                drop(executor);
                for worker in workers {
                    worker.join().expect("the worker stops");
                }
            }

            /// The function that destroys discarded tasks runs for what shutdown drops and for what is spawned after it, once
            /// for each task, and never for a task that ran to its end.
            #[test]
            fn the_discard_function_destroys_every_task_that_does_not_run() {
                let executor = make(2);
                let seen = Arc::new(AtomicUsize::new(0));
                let counted = Arc::clone(&seen);
                assert!(executor.on_discard(move |runnable| {
                    counted.fetch_add(1, Ordering::SeqCst);
                    drop(runnable);
                }));
                let drops = Drops::default();
                executor.spawn(drops.finishing(1)).detach();
                tick_all(&executor);
                assert_eq!((seen.load(Ordering::SeqCst), drops.count()), (0, 1));
                let waiting: Vec<_> = (0..3).map(|_| executor.spawn(drops.waiting())).collect();
                tick_all(&executor);
                let queued: Vec<_> = (0..2).map(|_| executor.spawn(drops.waiting())).collect();
                executor.shutdown();
                assert_eq!(seen.load(Ordering::SeqCst), 5);
                assert_eq!(drops.count(), 6);
                executor.spawn(drops.waiting()).detach();
                assert_eq!(seen.load(Ordering::SeqCst), 6);
                assert_eq!(drops.count(), 7);
                drop((waiting, queued));
            }

            #[test]
            fn the_discard_function_is_set_once() {
                let executor = make(1);
                assert!(executor.on_discard(drop));
                assert!(!executor.on_discard(|_| unreachable!("the first function stays")));
            }

            #[test]
            fn run_is_a_future_that_ends_when_the_executor_does() {
                let executor = make(1);
                let mut run = Box::pin(executor.run());
                let waker = Waker::noop();
                let mut cx = Context::from_waker(waker);
                assert_eq!(Pin::new(&mut run).poll(&mut cx), Poll::Pending);
                executor.spawn(async {}).detach();
                assert_eq!(Pin::new(&mut run).poll(&mut cx), Poll::Pending);
                executor.shutdown();
                assert_eq!(Pin::new(&mut run).poll(&mut cx), Poll::Ready(()));
            }
        }
    };
}

/// Yields once: wakes itself and returns to the executor before it goes on.
async fn yield_once() {
    let mut yielded = false;
    poll_fn(move |cx| {
        if yielded {
            return Poll::Ready(());
        }
        yielded = true;
        cx.waker().wake_by_ref();
        Poll::Pending
    })
    .await;
}

/// Workers that let a task of the shared queue go ahead of each yield move tasks between queues; shutting down while
/// they do it drops every future once and finishes every handle.
#[test]
fn shutdown_while_yields_admit_shared_tasks_drops_every_future_once() {
    const ROUNDS: usize = if cfg!(miri) { 2 } else { 200 };
    const TASKS: usize = if cfg!(miri) { 6 } else { 32 };
    for _ in 0..ROUNDS {
        let executor = Arc::new(Executor::with_local_queues(2).with_yields_admitting_shared());
        let workers: Vec<_> = (0..2)
            .map(|_| {
                let run = executor.run();
                thread::spawn(move || block_on(run))
            })
            .collect();
        let drops = Drops::default();
        let yields = Arc::new(AtomicUsize::new(0));
        let tasks: Vec<_> = (0..TASKS)
            .map(|_| {
                let (guard, yields) = (Guard(drops.clone()), Arc::clone(&yields));
                executor.spawn(async move {
                    let _guard = guard;
                    loop {
                        yields.fetch_add(1, Ordering::SeqCst);
                        yield_once().await;
                    }
                })
            })
            .collect();
        while yields.load(Ordering::SeqCst) < 2 {
            thread::yield_now();
        }
        executor.shutdown();
        for worker in workers {
            worker.join().expect("a worker panicked");
        }
        assert_eq!(drops.count(), TASKS);
        assert_eq!(executor.registered(), 0);
        for task in tasks {
            assert_eq!(block_on(task.fallible()), None::<()>);
        }
    }
}

suite!(shared_queue, Executor::new);
suite!(local_queues, Executor::with_local_queues);
suite!(stealable_slots, Executor::with_stealable_slots);
suite!(queued_handoff, Executor::with_queued_handoff);
suite!(queued_handoff_with_a_shared_slot, |workers| {
    Executor::with_queued_handoff(workers)
        .with_next_task_slot(NextTask::Shared)
        .with_newest_in_slot()
});
suite!(queued_handoff_with_a_private_slot, |workers| {
    Executor::with_queued_handoff(workers).with_next_task_slot(NextTask::Private)
});
suite!(
    queued_handoff_with_a_private_slot_for_the_newest,
    |workers| {
        Executor::with_queued_handoff(workers)
            .with_next_task_slot(NextTask::Private)
            .with_newest_in_slot()
    }
);
suite!(queued_handoff_with_yielded_waiting, |workers| {
    Executor::with_queued_handoff(workers).with_yielded_waiting(2)
});
suite!(queued_handoff_with_half_stealing, |workers| {
    Executor::with_queued_handoff(workers).with_half_stealing()
});
suite!(owned_queues, Executor::with_owned_queues);
suite!(lending_queues, Executor::with_lending_queues);
suite!(watched_queues, watched);
suite!(selective_wakes, Executor::with_selective_wakes);

/// Lending links two executors, and neither link may keep either of them alive.
#[test]
fn executors_lending_to_themselves_or_each_other_are_freed() {
    let alone = Executor::new(1);
    alone.lend_to(&alone, 1);
    let watched = alone.watch();
    drop(alone);
    assert!(watched.upgrade().is_none(), "lending to itself kept it");

    let (first, second) = (Executor::new(1), Executor::new(1));
    first.lend_to(&second, 1);
    second.lend_to(&first, 1);
    let watched = (first.watch(), second.watch());
    drop((first, second));
    assert!(watched.0.upgrade().is_none() && watched.1.upgrade().is_none());
}

/// A thread driving `executor` until it shuts down.
fn worker(executor: &Arc<Executor>) -> thread::JoinHandle<()> {
    let executor = Arc::clone(executor);
    thread::spawn(move || block_on(executor.run()))
}

/// A source whose one worker is held in a task, so that whatever else it is given waits for a borrower.
struct Held {
    source: Arc<Executor>,
    release: std::sync::mpsc::Sender<()>,
    worker: thread::JoinHandle<()>,
}

impl Held {
    fn new(source: Arc<Executor>) -> Self {
        let worker = worker(&source);
        let (release, released) = std::sync::mpsc::channel::<()>();
        let (started, seen) = std::sync::mpsc::channel();
        source
            .spawn(async move {
                started.send(()).expect("the test waits");
                let _ = released.recv();
            })
            .detach();
        seen.recv_timeout(Duration::from_secs(10)).expect("held");
        Self {
            source,
            release,
            worker,
        }
    }

    fn end(self) {
        self.release.send(()).expect("held");
        self.source.shutdown();
        self.worker.join().expect("the worker ends");
    }
}

/// Spawns on the held source a task that reports the thread it ran on, and returns whether it ran soon.
fn runs_elsewhere(held: &Held) -> bool {
    let (ran, seen) = std::sync::mpsc::channel();
    held.source
        .spawn(async move {
            let _ = ran.send(());
        })
        .detach();
    seen.recv_timeout(Duration::from_millis(500)).is_ok()
}

#[test]
fn only_the_first_borrower_is_lent_to() {
    let source = Arc::new(Executor::new(1));
    let (first, second) = (Arc::new(Executor::new(1)), Arc::new(Executor::new(1)));
    source.lend_to(&first, 1);
    source.lend_to(&second, 1);
    let held = Held::new(Arc::clone(&source));

    let other = worker(&second);
    assert!(!runs_elsewhere(&held), "the second borrower took a task");
    let lent = worker(&first);
    assert!(runs_elsewhere(&held), "the first borrower took none");

    held.end();
    first.shutdown();
    second.shutdown();
    lent.join().expect("ends");
    other.join().expect("ends");
}

/// A borrowed task that panics, or is cancelled before anyone takes it, gives back the one place lent.
#[test]
fn a_lent_place_is_not_lost_to_a_task_that_panics_or_is_cancelled() {
    let source = Arc::new(Executor::new(1));
    let borrower = Arc::new(Executor::new(1));
    source.lend_to(&borrower, 1);
    let held = Held::new(Arc::clone(&source));

    let drops = Drops::default();
    drop(source.spawn(drops.waiting()));
    let panics = source.spawn(async { panic!("in a borrowed task") });
    let lent = worker(&borrower);
    for _ in 0..3 {
        assert!(runs_elsewhere(&held), "the place was not given back");
    }
    assert_eq!(drops.count(), 1);
    assert!(panics.is_finished());

    held.end();
    borrower.shutdown();
    lent.join().expect("the borrowing worker survived");
    drop(panics);
}

/// Both executors shut down at once while tasks are being lent: every future is dropped once and both are freed.
#[test]
fn shutting_both_down_during_lending_drops_every_task_once() {
    let rounds = if cfg!(miri) { 2 } else { 200 };
    for _ in 0..rounds {
        let source = Arc::new(Executor::new(1));
        let borrower = Arc::new(Executor::new(1));
        source.lend_to(&borrower, 1);
        let held = Held::new(Arc::clone(&source));
        let lent = worker(&borrower);
        let drops = Drops::default();
        let tasks: Vec<_> = (0..8).map(|_| source.spawn(drops.waiting())).collect();

        held.release.send(()).expect("held");
        let stopping = {
            let borrower = Arc::clone(&borrower);
            thread::spawn(move || borrower.shutdown())
        };
        source.shutdown();
        stopping.join().expect("shuts down");
        held.worker.join().expect("ends");
        lent.join().expect("ends");
        let watched = (source.watch(), borrower.watch());
        drop((tasks, source, held.source, borrower));
        let waited = Instant::now();
        while drops.count() < 8 || watched.0.upgrade().is_some() || watched.1.upgrade().is_some() {
            assert!(
                waited.elapsed() < Duration::from_secs(10),
                "{} dropped",
                drops.count()
            );
            thread::yield_now();
        }
        assert_eq!(drops.count(), 8);
    }
}
