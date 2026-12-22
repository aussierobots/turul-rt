//! `CancellationToken` and `CancelledFuture`: the public behaviour, one case at a time.

mod common;

use std::future::Future;
use std::pin::pin;
use std::sync::Arc;
use std::task::{Context, Poll, Waker};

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
    let mut waiting = Box::pin(token.cancelled());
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
