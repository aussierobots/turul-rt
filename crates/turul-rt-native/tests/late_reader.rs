//! An accepted socket is read however late its task runs after it is woken.
//!
//! A test binary of its own, so that nothing else waits in the reactor: its own thread does, and has begun its next wait
//! by the time the late task asks again.

// The test is its own executor: it polls the socket from its own thread, as late as it likes.
#![allow(clippy::disallowed_methods)]

use std::io::Write;
use std::net::TcpStream as Peer;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::task::{Context, Poll, Wake, Waker};
use std::thread;
use std::time::Duration;

use futures_io::AsyncRead;
use turul_rt_native::Runtime;
use turul_rt_native::net::{TcpListener, TcpStream};

/// Says each time it is woken.
struct Woken(Sender<()>);

impl Wake for Woken {
    fn wake(self: Arc<Self>) {
        let _ = self.0.send(());
    }
}

/// Sends a byte to `stream` while its read waits, and reads it in a task that runs late after each wake-up.
fn read_late(stream: &mut TcpStream, peer: &mut Peer, waker: &Waker, wakes: &Receiver<()>) {
    let mut cx = Context::from_waker(waker);
    let mut buffer = [0; 16];
    while wakes.try_recv().is_ok() {}
    assert!(
        Pin::new(&mut *stream)
            .poll_read(&mut cx, &mut buffer)
            .is_pending()
    );
    peer.write_all(b"x").unwrap();
    wakes
        .recv_timeout(Duration::from_secs(5))
        .expect("the reader was not woken");
    // As late as a task queued behind others runs: the reactor has begun another wait by then.
    thread::sleep(Duration::from_millis(2));
    let Poll::Ready(read) = Pin::new(&mut *stream).poll_read(&mut cx, &mut buffer) else {
        panic!("woken for what had arrived, and not reading it");
    };
    assert_eq!(read.unwrap(), 1);
}

#[test]
fn an_accepted_socket_is_read_by_a_task_that_runs_late() {
    let runtime = Runtime::current_thread().unwrap();
    let (mut stream, mut peer) = runtime.block_on(async {
        let listener = TcpListener::bind(([127, 0, 0, 1], 0).into()).await.unwrap();
        let peer = Peer::connect(listener.local_addr().unwrap()).unwrap();
        let (stream, _) = listener.accept().await.unwrap();
        (stream, peer)
    });
    let (woken, wakes) = mpsc::channel();
    let waker = Waker::from(Arc::new(Woken(woken)));
    // After a read that found nothing, and then after one that did not fill the buffer: each leaves the next read to
    // wait before it asks the operating system.
    read_late(&mut stream, &mut peer, &waker, &wakes);
    read_late(&mut stream, &mut peer, &waker, &wakes);
}

/// Data that arrives after the read that emptied the socket and before the next is polled has no waker to wake.
#[test]
fn what_arrived_before_the_reader_waited_is_read() {
    let runtime = Runtime::current_thread().unwrap();
    let (mut stream, mut peer) = runtime.block_on(async {
        let listener = TcpListener::bind(([127, 0, 0, 1], 0).into()).await.unwrap();
        let peer = Peer::connect(listener.local_addr().unwrap()).unwrap();
        let (stream, _) = listener.accept().await.unwrap();
        (stream, peer)
    });
    let (woken, wakes) = mpsc::channel();
    let waker = Waker::from(Arc::new(Woken(woken)));
    let mut cx = Context::from_waker(&waker);
    for _ in 0..3 {
        // Leaves the socket emptied by a read that did not fill its buffer.
        read_late(&mut stream, &mut peer, &waker, &wakes);
        peer.write_all(b"y").unwrap();
        thread::sleep(Duration::from_millis(5));
        let mut buffer = [0; 16];
        while wakes.try_recv().is_ok() {}
        let read = loop {
            if let Poll::Ready(read) = Pin::new(&mut stream).poll_read(&mut cx, &mut buffer) {
                break read;
            }
            wakes
                .recv_timeout(Duration::from_secs(5))
                .expect("what had arrived was never reported");
        };
        assert_eq!(read.unwrap(), 1);
    }
}
