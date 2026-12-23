//! What a runtime on a reactor of its own holds on to, and lets go of.

use std::future::Future;
use std::pin::{Pin, pin};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::sync::mpsc;
use std::task::{Context, Wake, Waker};
use std::thread;
use std::time::Duration;

use futures_io::AsyncRead;

use crate::driving::Source;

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
        let (begin, begun) = mpsc::channel();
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
        let (answer, answered) = mpsc::channel();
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

/// A reactor that can no longer wait for events fails what waits on it, and what comes later, and the runtime runs on.
#[allow(clippy::disallowed_methods)]
#[test]
fn a_failed_reactor_fails_its_sockets() {
    const PATIENCE: Duration = Duration::from_secs(5);
    for driver in [Driver::Mio, Driver::MioPerWorker, Driver::MioFew] {
        let name = driver.name();
        let runtime = runtime(driver, 2);
        let (waits, waiting) = mpsc::channel();
        let (answer, answered) = mpsc::channel();
        let accepting = answer.clone();
        let accept_waits = waits.clone();
        drop(runtime.handle().spawn(async move {
            let listener = TcpListener::bind(([127, 0, 0, 1], 0).into()).await.unwrap();
            accept_waits.send(()).unwrap();
            let failed = listener.accept().await.is_err();
            accepting.send(("accept", failed)).unwrap();
        }));
        drop(runtime.handle().spawn(async move {
            let listener = TcpListener::bind(([127, 0, 0, 1], 0).into()).await.unwrap();
            let _peer = std::net::TcpStream::connect(listener.local_addr().unwrap()).unwrap();
            let (mut stream, _) = listener.accept().await.unwrap();
            waits.send(()).unwrap();
            let read = std::future::poll_fn(|cx| Pin::new(&mut stream).poll_read(cx, &mut [0; 1]));
            answer.send(("read", read.await.is_err())).unwrap();
        }));
        for _ in 0..2 {
            waiting.recv_timeout(PATIENCE).unwrap();
        }
        // Long enough for both to be waiting.
        thread::sleep(Duration::from_millis(20));
        for index in 0..2 {
            let reactor = runtime.sockets.reactor_of(index).unwrap();
            reactor
                .source()
                .break_next_wait
                .store(true, Ordering::SeqCst);
            reactor.source().interrupt();
        }
        for _ in 0..2 {
            let answer = answered.recv_timeout(PATIENCE);
            let (operation, failed) =
                answer.unwrap_or_else(|_| panic!("{name} left a socket waiting"));
            assert!(failed, "{name}: the {operation} did not fail");
        }
        // Each reactor's own failure is waited for before anything new is asked of it.
        for index in 0..2 {
            let reactor = runtime.sockets.reactor_of(index).unwrap();
            let patience = std::time::Instant::now();
            while !reactor.source().failed() {
                assert!(
                    patience.elapsed() < PATIENCE,
                    "{name}: a reactor did not fail"
                );
                thread::yield_now();
            }
        }
        runtime.block_on(async {
            let bound = TcpListener::bind(([127, 0, 0, 1], 0).into()).await;
            assert!(bound.is_err(), "{name} bound a socket nothing would serve");
        });
        let (ran, told) = mpsc::channel();
        drop(runtime.handle().spawn(async move { ran.send(()).unwrap() }));
        assert!(
            told.recv_timeout(PATIENCE).is_ok(),
            "{name} ran no more tasks"
        );
    }
}

/// A task that panics takes no worker with it, so the worker goes on serving sockets.
#[test]
#[allow(clippy::disallowed_methods)]
fn a_task_that_panics_leaves_the_sockets_served() {
    for driver in [Driver::Mio, Driver::MioPerWorker, Driver::MioFew] {
        let runtime = runtime(driver, 1);
        let panicked = runtime
            .handle()
            .spawn(async { panic!("a task that panics") });
        runtime.block_on(async {
            assert!(panicked.await.is_err());
        });
        let (answer, answered) = mpsc::channel();
        drop(runtime.handle().spawn(async move {
            let listener = TcpListener::bind(([127, 0, 0, 1], 0).into()).await.unwrap();
            let address = listener.local_addr().unwrap();
            let peer = thread::spawn(move || {
                thread::sleep(Duration::from_millis(20));
                std::net::TcpStream::connect(address).unwrap()
            });
            listener.accept().await.unwrap();
            drop(peer.join().unwrap());
            answer.send(()).unwrap();
        }));
        let served = answered.recv_timeout(Duration::from_secs(5));
        assert!(served.is_ok(), "{} never accepted", driver.name());
    }
}

/// Where each worker has a reactor, the failure of one leaves new sockets to the others.
#[allow(clippy::disallowed_methods)]
#[test]
fn a_failed_reactor_is_given_no_more_sockets() {
    let runtime = runtime(Driver::MioPerWorker, 2);
    let failing = runtime.sockets.reactor_of(1).unwrap();
    failing
        .source()
        .break_next_wait
        .store(true, Ordering::SeqCst);
    failing.source().interrupt();
    let patience = std::time::Instant::now();
    while !failing.source().failed() {
        assert!(patience.elapsed() < Duration::from_secs(5), "did not fail");
        thread::yield_now();
    }
    runtime.block_on(async {
        for _ in 0..4 {
            let listener = TcpListener::bind(([127, 0, 0, 1], 0).into()).await.unwrap();
            let _peer = std::net::TcpStream::connect(listener.local_addr().unwrap()).unwrap();
            listener.accept().await.unwrap();
        }
    });
}
