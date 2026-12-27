//! Models of the task record's completion, abort and join protocol, and of the places for reserved work, checked under
//! every thread interleaving by loom.
//! Run with `scripts/check-loom.sh`; without `--cfg loom` this file is empty.
//!
//! A lost wake-up shows as a deadlock: the thread that waits is parked and nothing wakes it.
#![cfg(loom)]

mod common;

use std::future::{Future, pending, poll_fn};
use std::pin::pin;
use std::task::{Context, Poll, Waker};

use common::Manual;
use loom::future::block_on;
use loom::sync::Arc;
use loom::sync::atomic::{AtomicBool, Ordering};
use loom::thread;
use turul_rt_core::{ErasedTask, JoinHandle, RuntimeHandle};

fn spawn<F>(future: F) -> (JoinHandle<F::Output>, ErasedTask)
where
    F: Future + Send + 'static,
    F::Output: Send + 'static,
{
    let backend = Manual::default();
    let handle = RuntimeHandle::new(backend.clone());
    let join = handle.spawn(future);
    let task = backend.take_tasks().pop().expect("one task was spawned");
    (join, task)
}

/// Sets a flag when it is dropped, to show when the future that owns it was dropped.
struct SetOnDrop(Arc<AtomicBool>);

impl Drop for SetOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

/// A future that is never ready and owns a [`SetOnDrop`], with the flag it sets.
fn holding_a_guard() -> (impl Future<Output = ()> + Send + 'static, Arc<AtomicBool>) {
    let dropped = Arc::new(AtomicBool::new(false));
    let guard = SetOnDrop(Arc::clone(&dropped));
    (
        async move {
            let _guard = guard;
            pending::<()>().await;
        },
        dropped,
    )
}

/// Polls `task` on the calling thread until it completes, parking between polls.
fn run(task: ErasedTask) {
    let mut task = task;
    block_on(poll_fn(move |cx| task.as_mut().poll(cx)));
}

/// A result stored by the task's thread is seen by the thread awaiting the handle, whichever runs first.
#[test]
fn the_joiner_sees_a_result_stored_concurrently() {
    loom::model(|| {
        let (join, task) = spawn(async { 5 });
        let runner = thread::spawn(move || run(task));
        assert_eq!(block_on(join).expect("the task finishes"), 5);
        runner.join().unwrap();
    });
}

/// An abort that races the task's poll wakes it: the task ends as cancelled and its thread is not left parked.
#[test]
fn an_abort_racing_a_poll_wakes_the_task() {
    loom::model(|| {
        let (join, task) = spawn(pending::<()>());
        let runner = thread::spawn(move || run(task));
        join.abort();
        let error = block_on(join).expect_err("the task was cancelled");
        assert!(error.is_cancelled());
        runner.join().unwrap();
    });
}

/// The same for a poll that has nothing new to register: the task was polled before with the same waker.
#[test]
fn an_abort_racing_a_later_poll_wakes_the_task() {
    loom::model(|| {
        let mut yielded = false;
        let (join, task) = spawn(poll_fn(move |cx| {
            if !yielded {
                yielded = true;
                cx.waker().wake_by_ref();
            }
            Poll::<()>::Pending
        }));
        let runner = thread::spawn(move || run(task));
        join.abort();
        let error = block_on(join).expect_err("the task was cancelled");
        assert!(error.is_cancelled());
        runner.join().unwrap();
    });
}

/// Aborting a task that has finished changes nothing: if the handle reported it finished before the abort, the
/// output is the task's.
#[test]
fn an_abort_after_the_task_finished_does_not_cancel_it() {
    loom::model(|| {
        let (join, task) = spawn(async { 7 });
        let runner = thread::spawn(move || run(task));
        let finished = join.is_finished();
        join.abort();
        let result = block_on(join);
        if finished {
            assert_eq!(result.expect("a finished task keeps its output"), 7);
        }
        runner.join().unwrap();
    });
}

/// A task dropped unfinished, as a runtime shutting down drops it, wakes the thread awaiting its handle.
#[test]
fn a_task_dropped_unfinished_wakes_the_joiner() {
    loom::model(|| {
        let (join, task) = spawn(pending::<()>());
        let dropper = thread::spawn(move || drop(task));
        let error = block_on(join).expect_err("the task was dropped");
        assert!(error.is_cancelled());
        dropper.join().unwrap();
    });
}

/// Once the handle reports the task finished, polling it returns the result.
#[test]
fn a_finished_handle_polls_ready() {
    loom::model(|| {
        let (mut join, task) = spawn(async { 9 });
        let runner = thread::spawn(move || run(task));
        while !join.is_finished() {
            thread::yield_now();
        }
        let polled = pin!(&mut join).poll(&mut Context::from_waker(Waker::noop()));
        assert!(matches!(polled, Poll::Ready(Ok(9))));
        runner.join().unwrap();
    });
}

/// An aborted task's future is dropped before the handle reports the cancellation, so what the future holds is
/// released by then.
#[test]
fn an_aborted_tasks_future_is_dropped_before_the_handle_reports_it() {
    loom::model(|| {
        let (future, dropped) = holding_a_guard();
        let (join, task) = spawn(future);
        let runner = thread::spawn(move || run(task));
        join.abort();
        assert!(block_on(join).expect_err("cancelled").is_cancelled());
        assert!(dropped.load(Ordering::SeqCst));
        runner.join().unwrap();
    });
}

/// A task dropped by its backend drops its future before the handle reports the cancellation.
#[test]
fn a_dropped_tasks_future_is_dropped_before_the_handle_reports_it() {
    loom::model(|| {
        let (future, dropped) = holding_a_guard();
        let (join, task) = spawn(future);
        let dropper = thread::spawn(move || drop(task));
        assert!(block_on(join).expect_err("cancelled").is_cancelled());
        assert!(dropped.load(Ordering::SeqCst));
        dropper.join().unwrap();
    });
}

/// A handle polled first with one waker and then with another wakes the second: each poll registers its waker.
#[test]
fn a_handle_polled_with_a_new_waker_wakes_the_new_one() {
    loom::model(|| {
        let (mut join, task) = spawn(async { 3 });
        let first = pin!(&mut join).poll(&mut Context::from_waker(Waker::noop()));
        assert!(first.is_pending());
        let runner = thread::spawn(move || run(task));
        assert_eq!(block_on(join).expect("the task finishes"), 3);
        runner.join().unwrap();
    });
}

/// A task polled first with one waker and then with another is woken through the second: each poll registers its
/// waker, so an abort reaches the poll that is waiting.
#[test]
fn a_task_polled_with_a_new_waker_is_woken_through_the_new_one() {
    loom::model(|| {
        let (join, mut task) = spawn(pending::<()>());
        let first = task.as_mut().poll(&mut Context::from_waker(Waker::noop()));
        assert!(first.is_pending());
        let runner = thread::spawn(move || run(task));
        join.abort();
        assert!(block_on(join).expect_err("cancelled").is_cancelled());
        runner.join().unwrap();
    });
}

#[test]
fn a_place_is_given_to_one_holder_and_what_it_did_is_seen_by_the_next() {
    loom::model(|| {
        let handle = RuntimeHandle::new(Manual::default());
        assert!(handle.limit_reservations(1));
        let done = Arc::new(AtomicBool::new(false));
        let place = handle.try_reserve().expect("free");
        let holder = {
            let done = Arc::clone(&done);
            thread::spawn(move || {
                done.store(true, Ordering::Relaxed);
                drop(place);
            })
        };
        let takers: Vec<_> = (0..2)
            .map(|_| {
                let (handle, done) = (handle.clone(), Arc::clone(&done));
                thread::spawn(move || match handle.try_reserve() {
                    Ok(place) => {
                        assert!(done.load(Ordering::Relaxed), "taken while held, or unseen");
                        Some(place)
                    }
                    Err(_) => None,
                })
            })
            .collect();
        let taken: Vec<_> = takers
            .into_iter()
            .map(|taker| taker.join().unwrap())
            .collect();
        assert!(
            taken.iter().flatten().count() <= 1,
            "two holders of one place"
        );
        holder.join().unwrap();
        drop(taken);
        assert!(handle.try_reserve().is_ok(), "a place stayed held");
    });
}
