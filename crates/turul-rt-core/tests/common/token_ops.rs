//! Random sequences of operations on a tree of cancellation tokens, replayed against more than one implementation so
//! that their observable behaviour can be compared step by step.

// Each test file uses a different part of this module.
#![allow(dead_code)]

use std::cell::RefCell;
use std::pin::pin;
use std::rc::Rc;
use std::task::{Context, Poll, Waker};

use proptest::prelude::*;

/// One step. Each index picks a live handle, modulo how many there are.
#[derive(Clone, Debug)]
pub enum Op {
    /// A new child of the handle.
    Child(usize),
    /// A second handle on the same token.
    Clone(usize),
    Cancel(usize),
    /// Drops a handle. A token lives on while any handle or any descendant does.
    Drop(usize),
}

pub fn sequences() -> impl Strategy<Value = Vec<Op>> {
    let index = 0..16usize;
    let op = prop_oneof![
        index.clone().prop_map(Op::Child),
        index.clone().prop_map(Op::Clone),
        index.clone().prop_map(Op::Cancel),
        index.prop_map(Op::Drop),
    ];
    prop::collection::vec(op, 0..48)
}

/// A cancellation token implementation under test.
pub trait Tokens {
    type Token: Clone;

    fn root() -> Self::Token;
    fn child(parent: &Self::Token) -> Self::Token;
    fn cancel(token: &Self::Token);
    fn is_cancelled(token: &Self::Token) -> bool;
    /// Whether awaiting the token's cancellation completes now.
    fn wait_is_ready(token: &Self::Token) -> bool;
}

/// What every live handle reports after each step: `(is_cancelled, wait_is_ready)`.
pub type Observations = Vec<Vec<(bool, bool)>>;

/// Replays `ops` from one root handle and records what every live handle reports after each step.
pub fn replay<K: Tokens>(ops: &[Op]) -> Observations {
    let mut live = vec![K::root()];
    let mut observed = Vec::new();
    for op in ops {
        let at = |index: &usize| index % live.len();
        match op {
            Op::Child(index) => live.push(K::child(&live[at(index)])),
            Op::Clone(index) => live.push(live[at(index)].clone()),
            Op::Cancel(index) => K::cancel(&live[at(index)]),
            Op::Drop(index) if live.len() > 1 => {
                let dropped = at(index);
                live.remove(dropped);
            }
            Op::Drop(_) => {}
        }
        observed.push(
            live.iter()
                .map(|token| (K::is_cancelled(token), K::wait_is_ready(token)))
                .collect(),
        );
    }
    observed
}

/// Polls a future once with a waker that does nothing.
pub fn ready_now(future: impl std::future::Future<Output = ()>) -> bool {
    let mut future = pin!(future);
    matches!(
        future
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop())),
        Poll::Ready(())
    )
}

/// turul-rt-core's token.
pub struct Ours;

impl Tokens for Ours {
    type Token = turul_rt_core::CancellationToken;

    fn root() -> Self::Token {
        turul_rt_core::CancellationToken::new()
    }

    fn child(parent: &Self::Token) -> Self::Token {
        parent.child_token()
    }

    fn cancel(token: &Self::Token) {
        token.cancel();
    }

    fn is_cancelled(token: &Self::Token) -> bool {
        token.is_cancelled()
    }

    fn wait_is_ready(token: &Self::Token) -> bool {
        ready_now(token.cancelled())
    }
}

/// A plain model of the semantics: a token is cancelled when it, or any token above it in the tree, was cancelled
/// through a handle. A token that every handle has dropped still passes a cancel from above down to its descendants.
pub struct Model;

#[derive(Clone)]
pub struct ModelToken {
    tree: Rc<RefCell<Vec<ModelNode>>>,
    node: usize,
}

struct ModelNode {
    parent: Option<usize>,
    cancelled: bool,
}

impl Tokens for Model {
    type Token = ModelToken;

    fn root() -> Self::Token {
        ModelToken {
            tree: Rc::new(RefCell::new(vec![ModelNode {
                parent: None,
                cancelled: false,
            }])),
            node: 0,
        }
    }

    fn child(parent: &Self::Token) -> Self::Token {
        let mut tree = parent.tree.borrow_mut();
        tree.push(ModelNode {
            parent: Some(parent.node),
            cancelled: false,
        });
        ModelToken {
            tree: Rc::clone(&parent.tree),
            node: tree.len() - 1,
        }
    }

    fn cancel(token: &Self::Token) {
        token.tree.borrow_mut()[token.node].cancelled = true;
    }

    fn is_cancelled(token: &Self::Token) -> bool {
        let tree = token.tree.borrow();
        let mut node = Some(token.node);
        while let Some(index) = node {
            if tree[index].cancelled {
                return true;
            }
            node = tree[index].parent;
        }
        false
    }

    fn wait_is_ready(token: &Self::Token) -> bool {
        Self::is_cancelled(token)
    }
}
