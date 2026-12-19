//! Models of the task record's completion, abort and join protocol, checked under every thread interleaving by loom.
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
use loom::thread;
use turul_rt::{ErasedTask, JoinHandle, RuntimeHandle};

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
