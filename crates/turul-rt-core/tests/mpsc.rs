//! The bounded `mpsc` channel, polled by hand.

use std::future::Future;
use std::pin::pin;
use std::sync::Arc;
use std::task::{Context, Poll, Waker};

use turul_rt_core::sync::mpsc::{self, SendError, TryRecvError, TrySendError};

mod common;
use common::Wakes;

/// Polls `future` once with a waker that does nothing.
fn poll_now<F: Future>(future: F) -> Poll<F::Output> {
    pin!(future).poll(&mut Context::from_waker(Waker::noop()))
}

#[test]
fn messages_arrive_in_the_order_they_were_sent() {
    let (tx, rx) = mpsc::channel(8);
    for i in 0..5 {
        assert!(matches!(poll_now(tx.send(i)), Poll::Ready(Ok(()))));
    }
    for i in 0..5 {
        assert_eq!(poll_now(rx.recv()), Poll::Ready(Some(i)));
    }
}

#[test]
fn a_full_channel_holds_the_sender_until_the_receiver_takes_a_message() {
    let (tx, rx) = mpsc::channel(1);
    assert!(matches!(poll_now(tx.send(1)), Poll::Ready(Ok(()))));
    let wakes = Arc::new(Wakes::default());
    let waker = Waker::from(Arc::clone(&wakes));
    let mut blocked = pin!(tx.send(2));
    let mut cx = Context::from_waker(&waker);
    assert!(blocked.as_mut().poll(&mut cx).is_pending());
    assert_eq!(poll_now(rx.recv()), Poll::Ready(Some(1)));
    assert_eq!(wakes.count(), 1, "making room did not wake the sender");
    assert!(matches!(
        blocked.as_mut().poll(&mut cx),
        Poll::Ready(Ok(()))
    ));
    assert_eq!(poll_now(rx.recv()), Poll::Ready(Some(2)));
}

#[test]
fn an_empty_channel_holds_the_receiver_until_a_message_is_sent() {
    let (tx, rx) = mpsc::channel(1);
    let wakes = Arc::new(Wakes::default());
    let waker = Waker::from(Arc::clone(&wakes));
    let mut cx = Context::from_waker(&waker);
    let mut waiting = pin!(rx.recv());
    assert!(waiting.as_mut().poll(&mut cx).is_pending());
    assert!(matches!(poll_now(tx.send(7)), Poll::Ready(Ok(()))));
    assert_eq!(wakes.count(), 1, "sending did not wake the receiver");
    assert_eq!(waiting.as_mut().poll(&mut cx), Poll::Ready(Some(7)));
}

#[test]
fn the_channel_closes_only_when_the_last_sender_drops() {
    let (tx, rx) = mpsc::channel(4);
    let other = tx.clone();
    assert!(matches!(poll_now(tx.send(1)), Poll::Ready(Ok(()))));
    drop(tx);
    assert!(poll_now(other.send(2)).is_ready());
    assert_eq!(poll_now(rx.recv()), Poll::Ready(Some(1)));
    assert_eq!(poll_now(rx.recv()), Poll::Ready(Some(2)));
    assert!(
        poll_now(rx.recv()).is_pending(),
        "closed while a sender remained"
    );
    drop(other);
    assert_eq!(poll_now(rx.recv()), Poll::Ready(None));
}

#[test]
fn a_closed_channel_still_delivers_what_was_queued() {
    let (tx, rx) = mpsc::channel(4);
    assert!(poll_now(tx.send(1)).is_ready());
    assert!(poll_now(tx.send(2)).is_ready());
    drop(tx);
    assert_eq!(poll_now(rx.recv()), Poll::Ready(Some(1)));
    assert_eq!(poll_now(rx.recv()), Poll::Ready(Some(2)));
    assert_eq!(poll_now(rx.recv()), Poll::Ready(None));
}

#[test]
fn sending_after_the_receiver_dropped_returns_the_value() {
    let (tx, rx) = mpsc::channel(1);
    drop(rx);
    assert_eq!(
        poll_now(tx.send("kept")),
        Poll::Ready(Err(SendError("kept")))
    );
}

#[test]
fn a_waiting_sender_is_released_when_the_receiver_drops() {
    let (tx, rx) = mpsc::channel(1);
    assert!(poll_now(tx.send(1)).is_ready());
    let wakes = Arc::new(Wakes::default());
    let waker = Waker::from(Arc::clone(&wakes));
    let mut cx = Context::from_waker(&waker);
    let mut blocked = pin!(tx.send(2));
    assert!(blocked.as_mut().poll(&mut cx).is_pending());
    drop(rx);
    assert_eq!(wakes.count(), 1);
    assert_eq!(
        blocked.as_mut().poll(&mut cx),
        Poll::Ready(Err(SendError(2)))
    );
}

#[test]
fn a_send_error_displays_and_compares() {
    let error = SendError(3);
    assert_eq!(error.to_string(), "sending on a closed channel");
    assert_eq!(format!("{error:?}"), "SendError(3)");
    assert_eq!(error, SendError(3));
    assert_ne!(error, SendError(4));
    let boxed: Box<dyn std::error::Error + Send + Sync> = Box::new(error);
    assert_eq!(boxed.to_string(), "sending on a closed channel");
}

#[test]
#[should_panic]
fn a_channel_of_no_capacity_is_refused() {
    let _ = mpsc::channel::<u8>(0);
}

#[test]
fn try_send_queues_where_there_is_room_and_returns_the_value_where_there_is_none() {
    let (tx, rx) = mpsc::channel(1);
    assert_eq!(tx.try_send(1), Ok(()));
    assert_eq!(tx.try_send(2), Err(TrySendError::Full(2)));
    assert_eq!(poll_now(rx.recv()), Poll::Ready(Some(1)));
    assert_eq!(tx.try_send(3), Ok(()));
    drop(rx);
    assert_eq!(tx.try_send(4), Err(TrySendError::Closed(4)));
}

#[test]
fn try_recv_takes_what_is_queued_and_tells_empty_from_closed() {
    let (tx, rx) = mpsc::channel(2);
    assert_eq!(rx.try_recv(), Err(TryRecvError::Empty));
    assert_eq!(tx.try_send(1), Ok(()));
    assert_eq!(tx.try_send(2), Ok(()));
    drop(tx);
    assert_eq!(rx.try_recv(), Ok(1));
    assert_eq!(rx.try_recv(), Ok(2));
    assert_eq!(rx.try_recv(), Err(TryRecvError::Closed));
}

#[test]
fn what_is_sent_without_waiting_wakes_a_waiting_receiver_and_what_is_taken_a_waiting_sender() {
    let (tx, rx) = mpsc::channel(1);
    let wakes = Arc::new(Wakes::default());
    let waker = Waker::from(Arc::clone(&wakes));
    let mut cx = Context::from_waker(&waker);
    let mut waiting = pin!(rx.recv());
    assert!(waiting.as_mut().poll(&mut cx).is_pending());
    assert_eq!(tx.try_send(1), Ok(()));
    assert_eq!(wakes.count(), 1, "try_send did not wake the receiver");
    assert_eq!(waiting.as_mut().poll(&mut cx), Poll::Ready(Some(1)));

    assert_eq!(tx.try_send(2), Ok(()));
    let mut blocked = pin!(tx.send(3));
    assert!(blocked.as_mut().poll(&mut cx).is_pending());
    assert_eq!(rx.try_recv(), Ok(2));
    assert_eq!(wakes.count(), 2, "try_recv did not wake the sender");
    assert!(matches!(
        blocked.as_mut().poll(&mut cx),
        Poll::Ready(Ok(()))
    ));
}
