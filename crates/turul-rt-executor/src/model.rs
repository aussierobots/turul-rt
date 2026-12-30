//! Loom models of the executor on its real code: a task spawned, woken or waiting while shutdown runs is dropped exactly
//! once, and a worker that sleeps while it runs is woken. The tasks' own bookkeeping in `async-task` is not modelled:
//! it uses the standard atomics, so these cover the interleavings of the executor's queues, registry and idle-worker
//! protocol around it.

use std::future::Future;
use std::pin::{Pin, pin};
use std::sync::Arc as StdArc;
use std::task::{Context, Poll, Wake, Waker};

use loom::sync::atomic::{AtomicUsize, Ordering};
use loom::sync::{Arc, Mutex};
use loom::thread::{self, Thread};

use crate::{Executor, NextTask, cleanup, lock};

/// A task that never finishes, counting its drops and, when asked, handing out its waker.
struct Probe {
    drops: Arc<AtomicUsize>,
    waker: Option<Arc<Mutex<Option<Waker>>>>,
    /// Taken by the destructor, as a lock that a waker holds would be.
    under: Option<Arc<Mutex<()>>>,
}

impl Probe {
    fn new(drops: &Arc<AtomicUsize>) -> Self {
        Self {
            drops: Arc::clone(drops),
            waker: None,
            under: None,
        }
    }
}

impl Future for Probe {
    type Output = ();

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        if let Some(slot) = &self.waker {
            *lock(slot) = Some(cx.waker().clone());
        }
        Poll::Pending
    }
}

impl Drop for Probe {
    fn drop(&mut self) {
        let _under = self.under.as_ref().map(|under| lock(under));
        self.drops.fetch_add(1, Ordering::SeqCst);
    }
}

struct Unpark(Thread);

impl Wake for Unpark {
    fn wake(self: StdArc<Self>) {
        self.0.unpark();
    }
}

/// Spawning and then ticking races with shutdown. Whether the task is queued before or after the queue closes, polled
/// before or after the registry closes, or taken after shutdown began, its future is dropped once.
#[test]
fn a_task_spawned_while_shutdown_runs_is_dropped_once() {
    loom::model(|| {
        let executor = Arc::new(Executor::new(1));
        let drops = Arc::new(AtomicUsize::new(0));
        let stopper = {
            let executor = Arc::clone(&executor);
            thread::spawn(move || executor.shutdown())
        };
        let task = executor.spawn(Probe::new(&drops));
        executor.try_tick();
        stopper.join().expect("shutdown panicked");
        cleanup::join();
        assert_eq!(drops.load(Ordering::SeqCst), 1);
        assert_eq!(executor.registered(), 0);
        drop(task);
    });
}

/// A waiting task whose waker is woken on another thread while shutdown runs is dropped once, and its handle finishes:
/// none is left in a queue that nothing reads. The waker holds a lock that the destructor takes, so a destructor run
/// inside the wake would never return.
fn a_wake_while_shutdown_runs_drops_the_waiting_task_once(build: fn() -> Executor) {
    loom::model(move || {
        let executor = Arc::new(build());
        let drops = Arc::new(AtomicUsize::new(0));
        let slot = Arc::new(Mutex::new(None));
        let held = Arc::new(Mutex::new(()));
        let task = executor.spawn(Probe {
            drops: Arc::clone(&drops),
            waker: Some(Arc::clone(&slot)),
            under: Some(Arc::clone(&held)),
        });
        assert!(executor.try_tick());
        let waker = lock(&slot).take().expect("the task was polled");
        // Loom does not see the atomics with which `async-task` decides which of the two wakes schedules the task. This
        // one, which both touch first, has it try both orders.
        let turn = Arc::new(AtomicUsize::new(0));
        let waking = {
            let turn = Arc::clone(&turn);
            thread::spawn(move || {
                let _held = lock(&held);
                turn.fetch_add(1, Ordering::SeqCst);
                waker.wake();
            })
        };
        turn.fetch_add(1, Ordering::SeqCst);
        executor.shutdown();
        waking.join().expect("the wake-up panicked");
        // A wake that raced the close left the task to another thread.
        cleanup::join();
        assert_eq!(drops.load(Ordering::SeqCst), 1);
        assert_eq!(executor.registered(), 0);
        assert!(task.is_finished());
    });
}

#[test]
fn a_wake_onto_the_shared_queue_racing_shutdown_drops_the_task_once() {
    a_wake_while_shutdown_runs_drops_the_waiting_task_once(|| Executor::new(1));
}

/// The wake-up goes to the queue of the worker that owns the task, which closes after the shared queue.
#[test]
fn a_wake_onto_an_owned_queue_racing_shutdown_drops_the_task_once() {
    a_wake_while_shutdown_runs_drops_the_waiting_task_once(|| Executor::with_owned_queues(1));
}

#[test]
fn a_wake_onto_a_lending_queue_racing_shutdown_drops_the_task_once() {
    a_wake_while_shutdown_runs_drops_the_waiting_task_once(|| Executor::with_lending_queues(1));
}

/// A borrower takes a waiting task while its source shuts down: whichever gets the task, its future is dropped once
/// and the place lent is given back.
#[test]
fn a_task_borrowed_while_its_source_shuts_down_is_dropped_once() {
    loom::model(|| {
        let source = Arc::new(Executor::new(1));
        let borrower = Arc::new(Executor::new(1));
        source.lend_to(&borrower, 1);
        // Stands for the source's one worker being held in a task, which is when the borrower is let take.
        source.core.running.store(1, Ordering::SeqCst);
        let drops = Arc::new(AtomicUsize::new(0));
        let task = source.spawn(Probe::new(&drops));
        let taking = {
            let borrower = Arc::clone(&borrower);
            thread::spawn(move || {
                if let Some((source, runnable)) = borrower.core.borrow() {
                    borrower.core.run_borrowed(&source, runnable);
                }
            })
        };
        source.shutdown();
        taking.join().expect("the borrower panicked");
        cleanup::join();
        assert_eq!(drops.load(Ordering::SeqCst), 1);
        assert_eq!(source.registered(), 0);
        assert_eq!(borrower.core.lent.load(Ordering::SeqCst), 0);
        drop(task);
    });
}

/// A task queued while the borrower holds the last lending place, whose pusher therefore wakes nobody, is not left
/// behind when the borrower finds its own take empty.
#[test]
fn a_borrower_does_not_leave_a_task_that_woke_nobody() {
    loom::model(|| {
        let source = Arc::new(Executor::new(1));
        let borrower = Arc::new(Executor::new(1));
        source.lend_to(&borrower, 1);
        source.core.running.store(1, Ordering::SeqCst);
        let drops = Arc::new(AtomicUsize::new(0));
        let first = source.spawn(Probe::new(&drops));
        let taking = {
            let borrower = Arc::clone(&borrower);
            thread::spawn(move || borrower.core.borrow())
        };
        // The source's own worker takes the first task, then more work arrives.
        let own = source.core.queue.pop().ok();
        let second = source.spawn(Probe::new(&drops));
        let pusher_saw_no_place = borrower.core.lent.load(Ordering::SeqCst) >= 1;
        let borrowed = taking.join().expect("the borrower panicked");
        assert!(
            borrowed.is_some() || !pusher_saw_no_place || source.core.queue.is_empty(),
            "a waiting task that woke nobody was left"
        );
        drop((own, borrowed));
        source.shutdown();
        cleanup::join();
        drop((first, second));
    });
}

/// A worker that runs the executor through `run` ends when shutdown comes, whether it is asleep, taking the task or
/// running it, and the task it did not finish is dropped once. A worker that slept through shutdown would never return,
/// which loom reports as a deadlock.
fn a_worker_ends_with_shutdown(build: fn() -> Executor) {
    loom::model(move || {
        let executor = Arc::new(build());
        let drops = Arc::new(AtomicUsize::new(0));
        let worker = {
            let executor = Arc::clone(&executor);
            thread::spawn(move || {
                let waker = Waker::from(StdArc::new(Unpark(thread::current())));
                let mut cx = Context::from_waker(&waker);
                let mut run = pin!(executor.run());
                while run.as_mut().poll(&mut cx).is_pending() {
                    thread::park();
                }
            })
        };
        let task = executor.spawn(Probe::new(&drops));
        executor.shutdown();
        worker.join().expect("the worker panicked");
        cleanup::join();
        assert_eq!(drops.load(Ordering::SeqCst), 1);
        drop(task);
    });
}

#[test]
fn a_worker_on_the_shared_queue_ends_with_shutdown() {
    a_worker_ends_with_shutdown(|| Executor::new(1));
}

#[test]
fn a_worker_with_a_local_queue_ends_with_shutdown() {
    a_worker_ends_with_shutdown(|| Executor::with_local_queues(1));
}

#[test]
fn a_worker_with_a_slot_ends_with_shutdown() {
    a_worker_ends_with_shutdown(|| Executor::with_stealable_slots(1));
}

#[test]
fn a_worker_with_selective_wakes_ends_with_shutdown() {
    a_worker_ends_with_shutdown(|| Executor::with_selective_wakes(1));
}

#[test]
fn a_task_spawned_from_a_worker_with_selective_wakes_is_dropped_once() {
    a_task_spawned_from_a_worker_is_dropped_once(|| Executor::with_selective_wakes(1));
}

#[test]
fn a_worker_with_an_owned_queue_ends_with_shutdown() {
    a_worker_ends_with_shutdown(|| Executor::with_owned_queues(1));
}

/// A task that yields once and then waits, counting its drop.
struct Yields {
    drops: Arc<AtomicUsize>,
    yielded: bool,
}

impl Future for Yields {
    type Output = ();

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        if !self.yielded {
            self.yielded = true;
            cx.waker().wake_by_ref();
        }
        Poll::Pending
    }
}

impl Drop for Yields {
    fn drop(&mut self) {
        self.drops.fetch_add(1, Ordering::SeqCst);
    }
}

/// A worker running a task that yields lets the task waiting in the shared queue onto its own queue first, and shutdown
/// racing with that drops both once.
#[test]
fn a_yield_that_admits_a_shared_task_racing_shutdown_drops_both_once() {
    loom::model(|| {
        let executor = Arc::new(Executor::with_local_queues(1).with_yields_admitting_shared());
        let drops = Arc::new(AtomicUsize::new(0));
        let yielding = executor.spawn(Yields {
            drops: Arc::clone(&drops),
            yielded: false,
        });
        let waiting = executor.spawn(Probe::new(&drops));
        let worker = {
            let executor = Arc::clone(&executor);
            thread::spawn(move || {
                let waker = Waker::from(StdArc::new(Unpark(thread::current())));
                let mut cx = Context::from_waker(&waker);
                let mut run = pin!(executor.run());
                while run.as_mut().poll(&mut cx).is_pending() {
                    thread::park();
                }
            })
        };
        executor.shutdown();
        worker.join().expect("the worker panicked");
        cleanup::join();
        assert_eq!(drops.load(Ordering::SeqCst), 2);
        assert_eq!(executor.registered(), 0);
        drop((yielding, waiting));
    });
}

/// A task that a worker's own task spawns goes to that worker's local queue or slot, and shutdown racing with it,
/// whether the worker has run the parent or not, drops the child once if it was made and never otherwise.
fn a_task_spawned_from_a_worker_is_dropped_once(build: fn() -> Executor) {
    loom::model(move || {
        let executor = Arc::new(build());
        let drops = Arc::new(AtomicUsize::new(0));
        let spawned = Arc::new(AtomicUsize::new(0));
        let worker = {
            let executor = Arc::clone(&executor);
            thread::spawn(move || {
                let waker = Waker::from(StdArc::new(Unpark(thread::current())));
                let mut cx = Context::from_waker(&waker);
                let mut run = pin!(executor.run());
                while run.as_mut().poll(&mut cx).is_pending() {
                    thread::park();
                }
            })
        };
        let (inner, child_drops, made) = (
            Arc::clone(&executor),
            Arc::clone(&drops),
            Arc::clone(&spawned),
        );
        executor
            .spawn(async move {
                made.fetch_add(1, Ordering::SeqCst);
                inner.spawn(Probe::new(&child_drops)).detach();
            })
            .detach();
        executor.shutdown();
        worker.join().expect("the worker panicked");
        cleanup::join();
        assert_eq!(drops.load(Ordering::SeqCst), spawned.load(Ordering::SeqCst));
        assert_eq!(executor.registered(), 0);
    });
}

#[test]
fn a_task_spawned_from_a_worker_on_the_shared_queue_is_dropped_once() {
    a_task_spawned_from_a_worker_is_dropped_once(|| Executor::new(1));
}

#[test]
fn a_task_spawned_from_a_worker_with_a_local_queue_is_dropped_once() {
    a_task_spawned_from_a_worker_is_dropped_once(|| Executor::with_local_queues(1));
}

#[test]
fn a_task_spawned_from_a_worker_with_a_slot_is_dropped_once() {
    a_task_spawned_from_a_worker_is_dropped_once(|| Executor::with_stealable_slots(1));
}

/// A one-worker executor with a next-task slot that only its worker takes from, for the newest task.
fn private_slot() -> Executor {
    Executor::with_queued_handoff(1)
        .with_next_task_slot(NextTask::Private)
        .with_newest_in_slot()
}

#[test]
fn a_task_spawned_from_a_worker_with_a_private_slot_is_dropped_once() {
    a_task_spawned_from_a_worker_is_dropped_once(private_slot);
}

#[test]
fn a_worker_with_a_private_slot_ends_with_shutdown() {
    a_worker_ends_with_shutdown(private_slot);
}

/// A task put out of a full slot by a newer one reaches the queue while shutdown closes both, and each is dropped once.
#[test]
fn a_task_displaced_from_a_slot_racing_shutdown_is_dropped_once() {
    loom::model(|| {
        let executor = Arc::new(private_slot());
        let drops = Arc::new(AtomicUsize::new(0));
        let spawned = Arc::new(AtomicUsize::new(0));
        let worker = {
            let executor = Arc::clone(&executor);
            thread::spawn(move || {
                let waker = Waker::from(StdArc::new(Unpark(thread::current())));
                let mut cx = Context::from_waker(&waker);
                let mut run = pin!(executor.run());
                while run.as_mut().poll(&mut cx).is_pending() {
                    thread::park();
                }
            })
        };
        let (inner, child_drops, made) = (
            Arc::clone(&executor),
            Arc::clone(&drops),
            Arc::clone(&spawned),
        );
        executor
            .spawn(async move {
                made.fetch_add(2, Ordering::SeqCst);
                inner.spawn(Probe::new(&child_drops)).detach();
                inner.spawn(Probe::new(&child_drops)).detach();
            })
            .detach();
        executor.shutdown();
        worker.join().expect("the worker panicked");
        cleanup::join();
        assert_eq!(drops.load(Ordering::SeqCst), spawned.load(Ordering::SeqCst));
        assert_eq!(executor.registered(), 0);
    });
}

#[test]
fn a_task_spawned_from_a_worker_with_an_owned_queue_is_dropped_once() {
    a_task_spawned_from_a_worker_is_dropped_once(|| Executor::with_owned_queues(1));
}

/// Two workers' queues that steal half, with three tasks waiting on the first.
fn three_tasks_on_one_of_two_queues(drops: &Arc<AtomicUsize>) -> Arc<Executor> {
    let executor = Arc::new(Executor::with_queued_handoff(2).with_half_stealing());
    let run = pin!(executor.run());
    let identity = run.hold_identity();
    for _ in 0..3 {
        executor.spawn(Probe::new(drops)).detach();
    }
    drop(identity);
    executor
}

/// Shutdown racing with a steal that takes a task and moves another to the thief's queue drops all three once.
#[test]
fn a_half_steal_racing_shutdown_drops_each_task_once() {
    loom::model(|| {
        let drops = Arc::new(AtomicUsize::new(0));
        let executor = three_tasks_on_one_of_two_queues(&drops);
        let thief = {
            let executor = Arc::clone(&executor);
            thread::spawn(move || drop(executor.core.find(Some(1), 1)))
        };
        executor.shutdown();
        thief.join().expect("the thief panicked");
        cleanup::join();
        assert_eq!(drops.load(Ordering::SeqCst), 3);
        assert_eq!(executor.registered(), 0);
    });
}

/// Parks until first polled, hands out its waker, and finishes on the next poll.
struct WaitsOnce {
    slot: Arc<Mutex<Option<Waker>>>,
    main: Thread,
    waited: bool,
}

impl Future for WaitsOnce {
    type Output = ();

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        if self.waited {
            return Poll::Ready(());
        }
        self.waited = true;
        *lock(&self.slot) = Some(cx.waker().clone());
        self.main.unpark();
        Poll::Pending
    }
}

/// A task spawned from outside as the worker goes to sleep, and then woken from outside, runs to its end: neither
/// wake-up is lost. A lost one leaves both threads parked, which the model reports.
fn a_task_from_outside_runs_to_its_end(build: fn() -> Executor) {
    loom::model(move || {
        let executor = Arc::new(build());
        let worker = {
            let executor = Arc::clone(&executor);
            thread::spawn(move || {
                let waker = Waker::from(StdArc::new(Unpark(thread::current())));
                let mut cx = Context::from_waker(&waker);
                let mut run = pin!(executor.run());
                while run.as_mut().poll(&mut cx).is_pending() {
                    thread::park();
                }
            })
        };
        let slot = Arc::new(Mutex::new(None::<Waker>));
        let mut task = pin!(executor.spawn(WaitsOnce {
            slot: Arc::clone(&slot),
            main: thread::current(),
            waited: false,
        }));
        loop {
            let given = lock(&slot).take();
            if let Some(waker) = given {
                waker.wake();
                break;
            }
            thread::park();
        }
        let waker = Waker::from(StdArc::new(Unpark(thread::current())));
        let mut cx = Context::from_waker(&waker);
        while task.as_mut().poll(&mut cx).is_pending() {
            thread::park();
        }
        executor.shutdown();
        worker.join().expect("the worker panicked");
        cleanup::join();
    });
}

#[test]
fn no_wake_up_is_lost_on_the_shared_queue() {
    a_task_from_outside_runs_to_its_end(|| Executor::new(1));
}

#[test]
fn no_wake_up_is_lost_with_a_local_queue() {
    a_task_from_outside_runs_to_its_end(|| Executor::with_local_queues(1));
}

#[test]
fn no_wake_up_is_lost_with_queued_handoff_and_half_stealing() {
    a_task_from_outside_runs_to_its_end(|| Executor::with_queued_handoff(1).with_half_stealing());
}

#[test]
fn no_wake_up_is_lost_with_a_private_slot() {
    a_task_from_outside_runs_to_its_end(private_slot);
}

#[test]
fn no_wake_up_is_lost_with_a_stealable_slot() {
    a_task_from_outside_runs_to_its_end(|| Executor::with_stealable_slots(1));
}

#[test]
fn no_wake_up_is_lost_with_selective_wakes() {
    a_task_from_outside_runs_to_its_end(|| Executor::with_selective_wakes(1));
}

#[test]
fn no_wake_up_is_lost_with_an_owned_queue() {
    a_task_from_outside_runs_to_its_end(|| Executor::with_owned_queues(1));
}

#[test]
fn no_wake_up_is_lost_with_a_lending_queue() {
    a_task_from_outside_runs_to_its_end(|| Executor::with_lending_queues(1));
}

/// Two workers and two tasks spawned from outside, each holding its worker until the other runs: both workers must be
/// awake, whichever takes which wake-up.
#[test]
fn no_wake_up_is_lost_with_two_workers_on_the_default() {
    loom::model(|| {
        let executor = Arc::new(Executor::with_queued_handoff(2).with_half_stealing());
        let flag = || Arc::new((Mutex::new(false), loom::sync::Condvar::new()));
        let (a, b) = (flag(), flag());
        let worker = |executor: &Arc<Executor>| {
            let executor = Arc::clone(executor);
            thread::spawn(move || {
                let waker = Waker::from(StdArc::new(Unpark(thread::current())));
                let mut cx = Context::from_waker(&waker);
                let mut run = pin!(executor.run());
                while run.as_mut().poll(&mut cx).is_pending() {
                    thread::park();
                }
            })
        };
        let workers = [worker(&executor), worker(&executor)];
        for (own, other) in [(a.clone(), b.clone()), (b.clone(), a.clone())] {
            executor.spawn(Meets { own, other }).detach();
        }
        for flag in [&a, &b] {
            let mut started = lock(&flag.0);
            while !*started {
                started = flag.1.wait(started).unwrap();
            }
        }
        executor.shutdown();
        for worker in workers {
            worker.join().expect("the worker panicked");
        }
        cleanup::join();
    });
}

/// Says that it has started, then waits on its thread for the other to start.
struct Meets {
    own: Arc<(Mutex<bool>, loom::sync::Condvar)>,
    other: Arc<(Mutex<bool>, loom::sync::Condvar)>,
}

impl Future for Meets {
    type Output = ();

    fn poll(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<()> {
        *lock(&self.own.0) = true;
        self.own.1.notify_all();
        let mut started = lock(&self.other.0);
        while !*started {
            started = self.other.1.wait(started).unwrap();
        }
        Poll::Ready(())
    }
}
