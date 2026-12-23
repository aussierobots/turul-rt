//! What a runtime on a reactor of its own holds on to, and lets go of.

use std::future::Future;
use std::pin::{Pin, pin};
use std::sync::Arc;
use std::task::{Context, Wake, Waker};
use std::thread;
use std::time::Duration;

use futures_io::AsyncRead;

use crate::net::TcpListener;
use crate::{Candidate, Driver, Runtime};

/// Counted by who still holds it, which `Waker::noop` cannot be.
struct Woken;

#[allow(clippy::manual_noop_waker)]
impl Wake for Woken {
    fn wake(self: Arc<Self>) {}
}

fn runtime(driver: Driver, workers: usize) -> Runtime {
    Runtime::start(
        Candidate::WorkerLocalHandoff.engine(workers),
        driver,
        workers,
    )
    .unwrap()
}

#[test]
fn a_dropped_runtime_releases_its_reactor() {
    for driver in [Driver::Mio, Driver::MioPerWorker, Driver::MioFew] {
        let runtime = runtime(driver, 2);
        let reactor = Arc::downgrade(&runtime.sockets.reactor_of(0).unwrap());
        // A task still computes as the runtime is dropped, so that shutting down takes longer than a watcher's period.
        let (begin, begun) = std::sync::mpsc::channel();
        drop(runtime.handle().spawn(async move {
            begin.send(()).unwrap();
            thread::sleep(Duration::from_millis(20));
        }));
        begun.recv().unwrap();
        drop(runtime);
        assert!(
            reactor.upgrade().is_none(),
            "{} kept its reactor",
            driver.name()
        );
    }
}

#[test]
fn a_cancelled_accept_keeps_no_waker() {
    for driver in [Driver::Reactor, Driver::Mio] {
        runtime(driver, 1).block_on(async {
            let listener = TcpListener::bind(([127, 0, 0, 1], 0).into()).await.unwrap();
            let woken = Arc::new(Woken);
            {
                let waker = Waker::from(woken.clone());
                let mut accepting = pin!(listener.accept());
                let polled = accepting.as_mut().poll(&mut Context::from_waker(&waker));
                assert!(polled.is_pending());
            }
            assert_eq!(Arc::strong_count(&woken), 1, "{}", driver.name());
        });
    }
}

#[test]
fn a_reader_that_is_replaced_keeps_no_waker() {
    for driver in [Driver::Reactor, Driver::Mio] {
        runtime(driver, 1).block_on(async {
            let listener = TcpListener::bind(([127, 0, 0, 1], 0).into()).await.unwrap();
            let peer = std::net::TcpStream::connect(listener.local_addr().unwrap()).unwrap();
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut read = |waker: &Waker| {
                let mut cx = Context::from_waker(waker);
                Pin::new(&mut stream).poll_read(&mut cx, &mut [0; 1])
            };
            let first = Arc::new(Woken);
            assert!(read(&Waker::from(first.clone())).is_pending());
            assert!(read(Waker::noop()).is_pending());
            assert_eq!(Arc::strong_count(&first), 1, "{}", driver.name());
            drop(peer);
        });
    }
}

/// A task may block its worker on a socket of its runtime; the worker is then the one that has to serve it.
#[test]
#[allow(clippy::disallowed_methods)]
fn a_task_that_blocks_on_a_socket_is_served() {
    for driver in [Driver::Mio, Driver::MioPerWorker, Driver::MioFew] {
        let runtime = Arc::new(runtime(driver, 1));
        let (answer, answered) = std::sync::mpsc::channel();
        let inner = Arc::clone(&runtime);
        drop(runtime.handle().spawn(async move {
            inner.block_on(async {
                let listener = TcpListener::bind(([127, 0, 0, 1], 0).into()).await.unwrap();
                let address = listener.local_addr().unwrap();
                // Connects late, so that the accept has to wait to be told of it.
                let peer = thread::spawn(move || {
                    thread::sleep(Duration::from_millis(20));
                    std::net::TcpStream::connect(address).unwrap()
                });
                listener.accept().await.unwrap();
                drop(peer.join().unwrap());
            });
            answer.send(()).unwrap();
        }));
        let served = answered.recv_timeout(Duration::from_secs(5));
        assert!(served.is_ok(), "{} never accepted", driver.name());
    }
}
