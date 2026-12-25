//! Cancellation tokens. A parent's cancel reaches every child; a child's
//! cancel never reaches its parent; `is_cancelled` is one atomic load.
//!
//! Built on `event-listener`, which has no runtime dependency. Its invariants are: the flag is set and the
//! children are walked under the `children` lock, so a child registered during a cancel is cancelled by the walk or
//! starts cancelled; waiters listen before they re-check the flag, so a cancel between check and wait is not lost.

use std::future::Future;
use std::pin::Pin;
use std::sync::PoisonError;
use std::task::{Context, Poll, Waker};

use event_listener::{Event, EventListener};
#[cfg(loom)]
use loom::sync::atomic::{AtomicBool, Ordering};
#[cfg(loom)]
use loom::sync::{Arc, Mutex};
#[cfg(not(loom))]
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(not(loom))]
use std::sync::{Arc, Mutex, Weak};

// A reference from a parent to a child that does not keep the child alive. Loom has no `Weak`, so the model keeps
// children alive instead; that changes when a token is freed and nothing about how a cancel and a registration race.
#[cfg(not(loom))]
type ChildLink = Weak<Inner>;
#[cfg(loom)]
type ChildLink = Arc<Inner>;

fn link(child: &Arc<Inner>) -> ChildLink {
    #[cfg(not(loom))]
    return Arc::downgrade(child);
    #[cfg(loom)]
    return Arc::clone(child);
}

fn upgrade(link: &ChildLink) -> Option<Arc<Inner>> {
    #[cfg(not(loom))]
    return link.upgrade();
    #[cfg(loom)]
    return Some(Arc::clone(link));
}

#[cfg(not(loom))]
fn is_alive(link: &ChildLink) -> bool {
    link.strong_count() > 0
}

#[cfg(loom)]
fn is_alive(_: &ChildLink) -> bool {
    true
}

/// Adds `child`, clearing the links of dropped children only when the list is full, and then leaving room for as many
/// again: a parent with many children does not scan them all for each new one, and the list stays within about twice
/// the number that were alive at once.
fn push_child(children: &mut Vec<ChildLink>, child: ChildLink) {
    if children.len() == children.capacity() {
        children.retain(is_alive);
        let live = children.len();
        children.reserve_exact(live.max(4));
    }
    children.push(child);
}

/// Cancellation signal. Clones share the same state.
#[derive(Clone)]
pub struct CancellationToken {
    inner: Arc<Inner>,
}

struct Inner {
    cancelled: AtomicBool,
    event: Event,
    children: Mutex<Vec<ChildLink>>,
    // Keeps the parent alive while this token is, so a cancel reaches a descendant even after the tokens between
    // it and the cancelled ancestor have been dropped.
    _parent: Option<Arc<Inner>>,
}

impl Inner {
    fn new(parent: Option<Arc<Inner>>) -> Arc<Self> {
        Arc::new(Self {
            cancelled: AtomicBool::new(false),
            event: Event::new(),
            children: Mutex::new(Vec::new()),
            _parent: parent,
        })
    }
}

// Freeing a token frees the parents that only it kept alive, one after another and not each from within the last.
// Loom's `Arc` cannot be taken apart, and its models are a few tokens deep.
#[cfg(not(loom))]
impl Drop for Inner {
    fn drop(&mut self) {
        let mut parent = self._parent.take();
        while let Some(mut inner) = parent.and_then(Arc::into_inner) {
            parent = inner._parent.take();
        }
    }
}

impl CancellationToken {
    pub fn new() -> Self {
        Self {
            inner: Inner::new(None),
        }
    }

    /// Whether this token, or an ancestor, has been cancelled. One atomic load.
    pub fn is_cancelled(&self) -> bool {
        self.inner.cancelled.load(Ordering::Acquire)
    }

    /// Cancels this token and every descendant. Idempotent.
    pub fn cancel(&self) {
        cancel_inner(&self.inner);
    }

    /// A token that is cancelled when this one is. Cancelling the child does not cancel this token.
    pub fn child_token(&self) -> Self {
        let child = Inner::new(Some(Arc::clone(&self.inner)));
        let mut children = self
            .inner
            .children
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if self.inner.cancelled.load(Ordering::Acquire) {
            child.cancelled.store(true, Ordering::Release);
        } else {
            push_child(&mut children, link(&child));
        }
        Self { inner: child }
    }

    /// Completes once this token is cancelled. Completes at once if it already is.
    pub fn cancelled(&self) -> CancelledFuture {
        CancelledFuture {
            inner: Arc::clone(&self.inner),
            listener: None,
            registered: None,
        }
    }
}

impl Default for CancellationToken {
    fn default() -> Self {
        Self::new()
    }
}

/// Cancels `inner` and its descendants. The descendants still to be done are kept in a list, not on the stack: a chain
/// of tokens each derived from the last has no bound on its depth.
fn cancel_inner(inner: &Inner) {
    let mut waiting = Vec::new();
    cancel_one(inner, &mut waiting);
    while let Some(link) = waiting.pop() {
        if let Some(child) = upgrade(&link) {
            cancel_one(&child, &mut waiting);
        }
    }
}

/// Cancels one token and adds its children to `waiting`.
fn cancel_one(inner: &Inner, waiting: &mut Vec<ChildLink>) {
    let mut children = {
        let mut children = inner
            .children
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if inner.cancelled.swap(true, Ordering::AcqRel) {
            return;
        }
        std::mem::take(&mut *children)
    };
    // Woken after the lock is released, so a waker may use the token.
    inner.event.notify(usize::MAX);
    waiting.append(&mut children);
}

/// Future returned by [`CancellationToken::cancelled`].
pub struct CancelledFuture {
    inner: Arc<Inner>,
    listener: Option<EventListener>,
    // The waker the listener holds. Polling the listener takes the event's lock even when the waker has not changed,
    // and a task that watches a token polls it on every one of its own polls, so tasks sharing a token would all
    // queue on that lock.
    registered: Option<Waker>,
}

impl Future for CancelledFuture {
    type Output = ();

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        loop {
            if self.inner.cancelled.load(Ordering::Acquire) {
                return Poll::Ready(());
            }
            // A cancel sets the flag before it wakes, so one that comes after this check wakes the registered waker.
            let same = |registered: &Waker| registered.will_wake(cx.waker());
            if self.registered.as_ref().is_some_and(same) {
                return Poll::Pending;
            }
            match self.listener.as_mut() {
                // Register first, then re-check the flag at the top of the loop.
                None => self.listener = Some(self.inner.event.listen()),
                Some(listener) => {
                    if Pin::new(listener).poll(cx).is_pending() {
                        self.registered = Some(cx.waker().clone());
                        return Poll::Pending;
                    }
                    self.listener = None;
                    self.registered = None;
                }
            }
        }
    }
}

#[cfg(all(test, not(loom)))]
mod tests {
    use super::*;

    fn links(token: &CancellationToken) -> usize {
        token.inner.children.lock().unwrap().len()
    }

    /// Short-lived children of a long-lived parent do not accumulate, and the live ones are still cancelled.
    #[test]
    fn the_links_of_dropped_children_are_cleared() {
        let parent = CancellationToken::new();
        let live: Vec<_> = (0..100).map(|_| parent.child_token()).collect();
        for _ in 0..10_000 {
            drop(parent.child_token());
        }
        assert!(links(&parent) < 1_000, "{} links", links(&parent));
        parent.cancel();
        assert!(live.iter().all(CancellationToken::is_cancelled));
    }

    /// A chain of children as deep as this is made by deriving each token from the last, and neither cancelling it
    /// nor freeing it may take stack in proportion.
    #[test]
    #[allow(clippy::disallowed_methods)]
    fn a_deep_chain_is_cancelled_and_dropped_without_recursion() {
        std::thread::Builder::new()
            .stack_size(128 * 1024)
            .spawn(|| {
                let root = CancellationToken::new();
                let mut leaf = root.child_token();
                for _ in 0..100_000 {
                    leaf = leaf.child_token();
                }
                root.cancel();
                assert!(leaf.is_cancelled());
                drop(root);
                drop(leaf);
            })
            .unwrap()
            .join()
            .unwrap();
    }
}
