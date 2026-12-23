//! When a worker's turn ends, under each budget. Time is a counter the tasks move, so nothing here waits for it.

// The test reads the real clock once, for the instant its own counts from.
#![allow(clippy::disallowed_methods)]

use std::cell::Cell;
use std::future::Future;
use std::pin::pin;
use std::sync::Arc;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::task::{Context, Poll, Wake, Waker};
use std::thread::{self, Thread};
use std::time::{Duration, Instant};

use turul_rt_executor::{Executor, Turn};

thread_local! {
    static PASSED: Cell<Duration> = const { Cell::new(Duration::ZERO) };
}

struct Unpark(Thread);

impl Wake for Unpark {
    fn wake(self: Arc<Self>) {
        self.0.unpark();
    }
}

fn block_on<F: Future>(future: F) -> F::Output {
    let mut future = pin!(future);
    let waker = Waker::from(Arc::new(Unpark(thread::current())));
    let mut cx = Context::from_waker(&waker);
    loop {
        if let Poll::Ready(value) = future.as_mut().poll(&mut cx) {
            return value;
        }
        thread::park();
    }
}

fn now() -> Instant {
    static BEGAN: OnceLock<Instant> = OnceLock::new();
    *BEGAN.get_or_init(Instant::now) + PASSED.get()
}

/// How many tasks one turn of a lone worker runs, when each takes `cost`.
fn ran_in_one_turn(executor: &Executor, run: &mut turul_rt_executor::Run, cost: Duration) -> usize {
    let ran = Arc::new(AtomicUsize::new(0));
    for _ in 0..1000 {
        let ran = Arc::clone(&ran);
        executor
            .spawn(async move {
                ran.fetch_add(1, Ordering::SeqCst);
                PASSED.set(PASSED.get() + cost);
            })
            .detach();
    }
    let mut cx = Context::from_waker(Waker::noop());
    assert!(pin!(&mut *run).poll(&mut cx).is_pending());
    let counted = ran.load(Ordering::SeqCst);
    // What the turn left is run before the next measurement.
    while executor.try_tick() {}
    counted
}

fn one_turn(turn: Turn, cost: Duration) -> usize {
    let executor = Executor::with_local_queues(1).with_turns(turn, now);
    let mut run = executor.run();
    ran_in_one_turn(&executor, &mut run, cost)
}

const SLICE: Duration = Duration::from_micros(100);
const MILLISECOND: Duration = Duration::from_millis(1);

#[test]
fn a_counted_turn_runs_that_many_tasks() {
    assert_eq!(one_turn(Turn::Tasks(20), SLICE), 20);
    assert_eq!(one_turn(Turn::Tasks(0), SLICE), 1);
}

#[test]
fn a_timed_turn_ends_with_the_task_that_spends_its_time() {
    assert_eq!(one_turn(Turn::Elapsed(MILLISECOND), SLICE), 10);
    assert_eq!(one_turn(Turn::Elapsed(MILLISECOND), MILLISECOND * 5), 1);
    assert_eq!(one_turn(Turn::Elapsed(MILLISECOND), Duration::ZERO), 200);
}

#[test]
fn an_adaptive_turn_stays_within_twice_its_time_once_it_has_seen_the_tasks() {
    let executor = Executor::with_local_queues(1).with_turns(Turn::Adaptive(MILLISECOND), now);
    let mut run = executor.run();
    // Short tasks first, so that the clock is read as rarely as it ever is when the long ones arrive.
    assert_eq!(ran_in_one_turn(&executor, &mut run, Duration::ZERO), 200);
    let first = ran_in_one_turn(&executor, &mut run, SLICE);
    assert!(
        (10..=16).contains(&first),
        "{first} tasks in the first turn of long ones"
    );
    let next = ran_in_one_turn(&executor, &mut run, SLICE);
    assert!((10..=16).contains(&next), "{next} tasks in the next turn");
}

/// Tasks that a worker destroys in place of running count towards its turn too, and no clock is read for them first.
#[test]
fn a_turn_that_begins_on_tasks_being_destroyed_ends_cleanly() {
    for _ in 0..50 {
        let executor = Executor::with_local_queues(1).with_turns(Turn::Adaptive(MILLISECOND), now);
        let run = executor.run();
        let worker = thread::spawn(move || block_on(run));
        let tasks: Vec<_> = (0..1000)
            .map(|_| executor.spawn(std::future::pending::<()>()))
            .collect();
        // All polled and waiting, and the worker asleep, so that shutting down queues them beside it.
        thread::sleep(Duration::from_millis(2));
        executor.shutdown();
        worker.join().expect("the worker panicked");
        drop(tasks);
    }
}
