//! Models of the cancellation token's concurrent paths, checked under every thread interleaving by loom.
//! Run with `scripts/check-loom.sh`; without `--cfg loom` this file is empty.
#![cfg(loom)]

use loom::thread;
use turul_rt_core::CancellationToken;

/// A cancel that races a waiter is never lost: the waiter completes whichever happens first.
#[test]
fn a_cancel_racing_a_waiter_is_not_lost() {
    loom::model(|| {
        let token = CancellationToken::new();
        let canceller = token.clone();
        let cancel = thread::spawn(move || canceller.cancel());
        loom::future::block_on(token.cancelled());
        cancel.join().unwrap();
        assert!(token.is_cancelled());
    });
}

/// A child created while its parent is being cancelled is cancelled: by the walk if it registered first, at creation
/// if the parent was already cancelled.
#[test]
fn a_child_created_during_a_cancel_is_cancelled() {
    loom::model(|| {
        let parent = CancellationToken::new();
        let canceller = parent.clone();
        let cancel = thread::spawn(move || canceller.cancel());
        let child = parent.child_token();
        cancel.join().unwrap();
        assert!(child.is_cancelled());
        loom::future::block_on(child.cancelled());
    });
}

/// Dropping the token between a root and its descendant while the root is cancelled still cancels the descendant.
/// The model holds children strongly, so this checks the race and not that the token is kept alive; the property and
/// differential tests check that.
#[test]
fn a_cancel_reaches_a_leaf_while_its_middle_token_is_dropped() {
    loom::model(|| {
        let root = CancellationToken::new();
        let middle = root.child_token();
        let leaf = middle.child_token();
        let canceller = root.clone();
        let cancel = thread::spawn(move || canceller.cancel());
        drop(middle);
        cancel.join().unwrap();
        assert!(leaf.is_cancelled());
    });
}

/// Two cancels of the same token, one of them through a child's parent, leave every token cancelled and wake a waiter.
#[test]
fn concurrent_cancels_of_a_parent_and_its_child_both_take_effect() {
    loom::model(|| {
        let parent = CancellationToken::new();
        let child = parent.child_token();
        let (parent_side, child_side) = (parent.clone(), child.clone());
        let a = thread::spawn(move || parent_side.cancel());
        let b = thread::spawn(move || child_side.cancel());
        loom::future::block_on(child.cancelled());
        a.join().unwrap();
        b.join().unwrap();
        assert!(parent.is_cancelled() && child.is_cancelled());
    });
}
