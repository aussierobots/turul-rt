//! A cancel wakes the futures waiting on the token and on its descendants, and a waker may use the token.

mod common;

use std::pin::pin;
use std::sync::Arc;
use std::sync::mpsc;
use std::task::{Context, Poll, Wake, Waker};
use std::time::Duration;

use common::Wakes;
use turul_rt_core::CancellationToken;

#[test]
fn cancelling_a_parent_wakes_a_waiter_on_a_grandchild() {
    let root = CancellationToken::new();
    let grandchild = root.child_token().child_token();
    let wakes = Arc::new(Wakes::default());
    let waker = Waker::from(Arc::clone(&wakes));
    let mut cx = Context::from_waker(&waker);
    let mut waiting = pin!(grandchild.cancelled());
    assert_eq!(waiting.as_mut().poll(&mut cx), Poll::Pending);
    root.cancel();
    assert_eq!(wakes.count(), 1);
    assert_eq!(waiting.as_mut().poll(&mut cx), Poll::Ready(()));
}

#[test]
fn a_waiter_polled_again_wakes_the_waker_it_was_last_polled_with() {
    let token = CancellationToken::new();
    let wakes = [Arc::new(Wakes::default()), Arc::new(Wakes::default())];
    let [first, last] = [0, 1].map(|i| Waker::from(Arc::clone(&wakes[i])));
    let mut waiting = pin!(token.cancelled());
    for waker in [&first, &first, &last, &last] {
        let mut cx = Context::from_waker(waker);
        assert_eq!(waiting.as_mut().poll(&mut cx), Poll::Pending);
    }
    token.cancel();
    assert_eq!([wakes[0].count(), wakes[1].count()], [0, 1]);
}

/// A waker that creates a child of the token being cancelled, as a task that runs inline when woken might.
struct UsesTheToken(CancellationToken);

impl Wake for UsesTheToken {
    fn wake(self: Arc<Self>) {
        let _ = self.0.child_token();
    }
}

#[test]
fn a_waker_may_use_the_token_that_is_waking_it() {
    let (done, finished) = mpsc::channel();
    // A plain thread, so that a deadlock fails the test on a timeout instead of hanging it; clippy.toml forbids it
    // elsewhere.
    #[allow(clippy::disallowed_methods)]
    let _thread = std::thread::spawn(move || {
        let token = CancellationToken::new();
        let waker = Waker::from(Arc::new(UsesTheToken(token.clone())));
        let mut waiting = pin!(token.cancelled());
        let _ = waiting.as_mut().poll(&mut Context::from_waker(&waker));
        token.cancel();
        let _ = done.send(());
    });
    assert!(
        finished.recv_timeout(Duration::from_secs(10)).is_ok(),
        "cancel deadlocked on a waker that used the token"
    );
}
