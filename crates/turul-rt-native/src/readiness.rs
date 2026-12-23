//! Whether one direction of a socket may be ready, under edge-triggered notification.
//!
//! The reactor records an event; an operation is tried only while the direction may be ready, and takes that back when
//! the operating system shows there is nothing more. Each event advances a count, and an operation takes back only what
//! it saw, so that an event arriving while it ran is not lost.

use std::sync::PoisonError;
use std::task::{Context, Poll, Waker};

#[cfg(readiness_model)]
use loom::sync::Mutex;
#[cfg(not(readiness_model))]
use std::sync::Mutex;

struct State {
    /// The operation is worth trying.
    ready: bool,
    /// The peer or the socket has closed this direction: it stays worth trying, since no further event may come.
    closed: bool,
    events: u64,
    /// Who waits, each under a key of its own.
    waiting: Vec<(usize, Waker)>,
}

pub(crate) struct Readiness(Mutex<State>);

impl Readiness {
    /// Ready, so that the first operation is tried before any event.
    pub(crate) fn new() -> Self {
        Self(Mutex::new(State {
            ready: true,
            closed: false,
            events: 0,
            waiting: Vec::new(),
        }))
    }

    fn state<T>(&self, with: impl FnOnce(&mut State) -> T) -> T {
        with(&mut self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// The events seen so far once the operation is worth trying; until then `cx` is woken by the next one. A waker
    /// replaces the one kept under the same `waiter`: a stream has one reader and one writer at a time, while several
    /// may accept on a listener, each under its own.
    pub(crate) fn poll_ready(&self, waiter: usize, cx: &mut Context<'_>) -> Poll<u64> {
        let mut replaced = None;
        let polled = self.state(|state| {
            if state.ready || state.closed {
                return Poll::Ready(state.events);
            }
            match state.waiting.iter_mut().find(|(key, _)| *key == waiter) {
                Some((_, waker)) if waker.will_wake(cx.waker()) => {}
                Some((_, waker)) => replaced = Some(std::mem::replace(waker, cx.waker().clone())),
                None => state.waiting.push((waiter, cx.waker().clone())),
            }
            Poll::Pending
        });
        // Outside the lock: the last waker of a task may run its destructor.
        drop(replaced);
        polled
    }

    /// `waiter` waits no longer.
    pub(crate) fn forget(&self, waiter: usize) {
        let forgotten = self.state(|state| {
            let at = state.waiting.iter().position(|(key, _)| *key == waiter)?;
            Some(state.waiting.swap_remove(at))
        });
        drop(forgotten);
    }

    /// A transfer after `seen` events took all there was.
    pub(crate) fn drained(&self, seen: u64) {
        self.state(|state| {
            if state.events == seen {
                state.ready = false;
            }
        });
    }

    /// An operation after `seen` events would block, which also shows that the direction is not closed.
    pub(crate) fn would_block(&self, seen: u64) {
        self.state(|state| {
            if state.events == seen {
                state.ready = false;
                state.closed = false;
            }
        });
    }

    /// An event arrived. The waiters are moved to `wake`, for the caller to wake once it holds no lock.
    pub(crate) fn event(&self, closed: bool, wake: &mut Vec<Waker>) {
        self.state(|state| {
            state.ready = true;
            state.closed |= closed;
            state.events += 1;
            wake.extend(state.waiting.drain(..).map(|(_, waker)| waker));
        });
    }
}

#[cfg(all(test, readiness_model))]
mod model {
    use std::task::Wake;

    use loom::sync::Arc;
    use loom::sync::atomic::{AtomicBool, Ordering};
    use loom::thread;

    use super::*;

    struct Flag(std::sync::atomic::AtomicBool);

    impl Wake for Flag {
        fn wake(self: std::sync::Arc<Self>) {
            self.0.store(true, std::sync::atomic::Ordering::SeqCst);
        }
    }

    /// Data arrives, and its event with it, while an operation finds nothing and begins to wait: the operation either
    /// takes the data or is woken.
    #[test]
    fn an_event_racing_an_operation_that_would_block_is_not_lost() {
        loom::model(|| {
            let readiness = Arc::new(Readiness::new());
            let data = Arc::new(AtomicBool::new(false));
            let arrival = {
                let (readiness, data) = (readiness.clone(), data.clone());
                thread::spawn(move || {
                    data.store(true, Ordering::SeqCst);
                    let mut wake = Vec::new();
                    readiness.event(false, &mut wake);
                    wake.into_iter().for_each(Waker::wake);
                })
            };
            let flag = std::sync::Arc::new(Flag(Default::default()));
            let waker = Waker::from(flag.clone());
            let mut cx = Context::from_waker(&waker);
            let taken = loop {
                let Poll::Ready(seen) = readiness.poll_ready(0, &mut cx) else {
                    break false;
                };
                if data.load(Ordering::SeqCst) {
                    break true;
                }
                readiness.would_block(seen);
            };
            arrival.join().expect("the arrival");
            assert!(taken || flag.0.load(std::sync::atomic::Ordering::SeqCst));
        });
    }
}

#[cfg(all(test, not(readiness_model)))]
mod tests {
    use super::*;

    fn poll(readiness: &Readiness) -> Poll<u64> {
        readiness.poll_ready(0, &mut Context::from_waker(Waker::noop()))
    }

    #[test]
    fn a_waiter_that_is_forgotten_is_not_woken_or_kept() {
        let readiness = Readiness::new();
        let Poll::Ready(seen) = poll(&readiness) else {
            panic!("a new direction is tried at once")
        };
        readiness.would_block(seen);
        assert!(poll(&readiness).is_pending());
        readiness.forget(0);
        let mut wake = Vec::new();
        readiness.event(false, &mut wake);
        assert!(wake.is_empty());
    }

    #[test]
    fn an_event_after_a_transfer_began_survives_its_taking_back() {
        let readiness = Readiness::new();
        let Poll::Ready(seen) = poll(&readiness) else {
            panic!("a new direction is tried at once")
        };
        readiness.event(false, &mut Vec::new());
        readiness.drained(seen);
        assert!(poll(&readiness).is_ready());
    }

    #[test]
    fn a_closed_direction_stays_ready_after_a_short_transfer() {
        let readiness = Readiness::new();
        readiness.event(true, &mut Vec::new());
        let Poll::Ready(seen) = poll(&readiness) else {
            panic!("closed is ready")
        };
        readiness.drained(seen);
        assert!(poll(&readiness).is_ready());
        readiness.would_block(seen);
        assert!(poll(&readiness).is_pending());
    }
}
