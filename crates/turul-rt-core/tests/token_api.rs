//! `CancellationToken` and `CancelledFuture`: the public behaviour, one case at a time.

mod common;

use std::future::Future;
use std::mem;
use std::pin::pin;
use std::sync::{Arc, Barrier};
use std::task::{Context, Poll, Waker};
use std::thread;

use common::Wakes;
use turul_rt_core::CancellationToken;

fn ready(token: &CancellationToken) -> bool {
    pin!(token.cancelled())
        .poll(&mut Context::from_waker(Waker::noop()))
        .is_ready()
}

#[test]
fn a_new_token_is_not_cancelled() {
    let token = CancellationToken::new();
    assert!(!token.is_cancelled());
    assert!(!ready(&token));
    assert!(!CancellationToken::default().is_cancelled());
}

#[test]
fn cancelling_is_seen_by_every_clone_and_is_idempotent() {
    let token = CancellationToken::new();
    let clone = token.clone();
    token.cancel();
    token.cancel();
    assert!(token.is_cancelled() && clone.is_cancelled());
    assert!(ready(&clone));
}

#[test]
fn a_child_is_cancelled_with_its_parent_but_not_the_reverse() {
    let parent = CancellationToken::new();
    let child = parent.child_token();
    child.cancel();
    assert!(child.is_cancelled());
    assert!(!parent.is_cancelled());
    let other = parent.child_token();
    parent.cancel();
    assert!(other.is_cancelled());
}

#[test]
fn a_child_of_a_cancelled_token_starts_cancelled() {
    let parent = CancellationToken::new();
    parent.cancel();
    assert!(parent.child_token().is_cancelled());
}

#[test]
fn a_cancel_reaches_a_descendant_below_dropped_tokens() {
    let root = CancellationToken::new();
    let leaf = root.child_token().child_token().child_token();
    root.cancel();
    assert!(leaf.is_cancelled());
}

#[test]
fn a_waiter_is_woken_once_by_a_cancel() {
    let token = CancellationToken::new();
    let wakes = Arc::new(Wakes::default());
    let waker = Waker::from(Arc::clone(&wakes));
    let mut cx = Context::from_waker(&waker);
    let mut waiting = pin!(token.cancelled());
    assert!(waiting.as_mut().poll(&mut cx).is_pending());
    token.cancel();
    token.cancel();
    assert_eq!(wakes.count(), 1);
    assert_eq!(waiting.as_mut().poll(&mut cx), Poll::Ready(()));
}

#[test]
fn many_waiters_are_all_woken() {
    let token = CancellationToken::new();
    let wakes = Arc::new(Wakes::default());
    let waker = Waker::from(Arc::clone(&wakes));
    let mut cx = Context::from_waker(&waker);
    let mut waiters: Vec<_> = (0..5).map(|_| Box::pin(token.cancelled())).collect();
    for waiter in &mut waiters {
        assert!(waiter.as_mut().poll(&mut cx).is_pending());
    }
    token.cancel();
    assert_eq!(wakes.count(), 5);
}

#[test]
fn a_dropped_waiter_does_not_stop_the_cancel() {
    let token = CancellationToken::new();
    let mut cx = Context::from_waker(Waker::noop());
    let mut waiting = Box::pin(token.cancelled());
    assert!(waiting.as_mut().poll(&mut cx).is_pending());
    drop(waiting);
    token.cancel();
    assert!(token.is_cancelled());
}

#[test]
fn a_token_cancelled_before_waiting_completes_on_the_first_poll() {
    let token = CancellationToken::new();
    token.cancel();
    assert!(ready(&token));
}

/// Deep enough that one stack frame a level would overflow [`small_stack`]. Miri looks for leaks and races, not depth.
const DEEP: usize = if cfg!(miri) { 40 } else { 100_000 };
/// How often a test of threads is repeated, for their steps to interleave in different orders.
const ROUNDS: usize = if cfg!(miri) { 3 } else { 20 };

fn small_stack() -> thread::Builder {
    thread::Builder::new().stack_size(128 * 1024)
}

/// The token `levels` below `token`, with no handle kept on those between.
fn descendant(token: &CancellationToken, levels: usize) -> CancellationToken {
    (1..levels).fold(token.child_token(), |parent, _| parent.child_token())
}

/// Runs each job on a thread of its own with a small stack, all of them released together.
fn at_once(jobs: Vec<Box<dyn FnOnce() + Send + '_>>) {
    let start = Barrier::new(jobs.len());
    thread::scope(|scope| {
        for job in jobs {
            let start = &start;
            let run = move || {
                start.wait();
                job();
            };
            small_stack().spawn_scoped(scope, run).unwrap();
        }
    });
}

#[test]
fn a_deep_chain_is_cancelled_without_stack_in_proportion() {
    let cancel = || {
        let root = CancellationToken::new();
        let leaf = descendant(&root, DEEP);
        root.cancel();
        assert!(leaf.is_cancelled());
    };
    small_stack().spawn(cancel).unwrap().join().unwrap();
}

/// The leaf is all that keeps the chain alive, so dropping it frees every token of it.
#[test]
fn a_deep_chain_never_cancelled_is_freed_without_stack_in_proportion() {
    let free = || drop(descendant(&CancellationToken::new(), DEEP));
    small_stack().spawn(free).unwrap().join().unwrap();
}

/// Whichever thread drops the last end of a forked chain frees what the ends shared.
#[test]
fn ends_of_a_chain_dropped_at_once_free_what_they_share() {
    for _ in 0..ROUNDS {
        let fork = descendant(&CancellationToken::new(), DEEP);
        let ends: [_; 3] = std::array::from_fn(|_| fork.child_token());
        drop(fork);
        at_once(
            ends.into_iter()
                .map(|end| Box::new(move || drop(end)) as Box<dyn FnOnce() + Send>)
                .collect(),
        );
    }
}

/// A cancel reaches every token still held while other threads drop the rest, ancestors of held tokens and whole
/// branches among them.
#[test]
fn a_branching_tree_is_cancelled_while_threads_drop_tokens_of_it() {
    const LEVELS: usize = if cfg!(miri) { 4 } else { 200 };
    for _ in 0..ROUNDS {
        let root = CancellationToken::new();
        let mut held = Vec::new();
        let [mut first, mut second] = [Vec::new(), Vec::new()];
        for branch in 0..4 {
            let mut node = root.child_token();
            for level in 0..LEVELS {
                // A fork at each level, its two ends for different threads, and a leaf kept below every other branch.
                let side = node.child_token();
                let next = node.child_token();
                let above = mem::replace(&mut node, next);
                let (mine, theirs) = if level % 2 == 0 {
                    (&mut first, &mut second)
                } else {
                    (&mut second, &mut first)
                };
                mine.push(side);
                theirs.push(above);
                if branch % 2 == 0 {
                    held.push(node.child_token());
                }
            }
            first.push(node);
        }
        at_once(vec![
            Box::new(move || drop(first)),
            Box::new(move || drop(second)),
            Box::new(|| root.cancel()),
        ]);
        assert_eq!(held.len(), 2 * LEVELS);
        assert!(held.iter().all(CancellationToken::is_cancelled));
    }
}
