//! What a runtime on a reactor of its own holds on to, and lets go of.

use std::future::{Future, poll_fn};
use std::io::Write;
use std::pin::{Pin, pin};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::task::{Context, Poll, Wake, Waker};
use std::thread;
use std::time::Duration;

use futures_io::AsyncRead;

use crate::driving::Source;

use crate::net::TcpListener;
use crate::{Candidate, Driver, Runtime, Turn, Turns, parse_turn};

/// Counted by who still holds it, which `Waker::noop` cannot be.
struct Woken;

#[allow(clippy::manual_noop_waker)]
impl Wake for Woken {
    fn wake(self: Arc<Self>) {}
}

fn runtime(driver: Driver, workers: usize) -> Runtime {
    runtime_taking(driver, workers, Turns::default())
}

fn runtime_taking(driver: Driver, workers: usize, turns: Turns) -> Runtime {
    Runtime::start(
        Candidate::WorkerLocalHandoff.engine_with(workers, turns),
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

/// Compute slices that ran while bytes sent to a runtime waited to be read, one entry for each of twenty sends, with two
/// workers that each have computing tasks to run.
#[derive(Default)]
struct Delays {
    /// Before the read was woken for the byte.
    woken: Vec<usize>,
    /// From then until the byte was read: the reading task waiting to run.
    queued: Vec<usize>,
    /// Both together.
    read: Vec<usize>,
}

/// The middle and the largest of `counts`. A thread that loses its processor stretches a send now and then, so it is the
/// middle one that says how the runtime behaves.
fn middle_and_most(counts: &[usize]) -> (usize, usize) {
    let mut sorted = counts.to_vec();
    sorted.sort_unstable();
    (
        sorted[sorted.len() / 2],
        sorted.last().copied().unwrap_or_default(),
    )
}

/// A task's waker that notes how many slices had run when it was last woken.
struct WakeNoted {
    task: Waker,
    slices: Arc<AtomicUsize>,
    noted: Arc<AtomicUsize>,
}

impl Wake for WakeNoted {
    fn wake(self: Arc<Self>) {
        self.noted
            .store(self.slices.load(Ordering::SeqCst), Ordering::SeqCst);
        self.task.wake_by_ref();
    }
}

#[allow(clippy::disallowed_methods)]
fn slices_before_a_read(runtime: &Runtime) -> Delays {
    const WORKERS: usize = 2;
    let slices = Arc::new(AtomicUsize::new(0));
    let woken = Arc::new(AtomicUsize::new(0));
    let done = Arc::new(AtomicBool::new(false));
    let (bound, port) = mpsc::channel();
    let (read, seen) = mpsc::channel();
    let (counted, noted) = (Arc::clone(&slices), Arc::clone(&woken));
    drop(runtime.handle().spawn(async move {
        let listener = TcpListener::bind(([127, 0, 0, 1], 0).into()).await.unwrap();
        bound.send(listener.local_addr().unwrap()).unwrap();
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut byte = [0; 1];
        while poll_fn(|cx| {
            let waker = Waker::from(Arc::new(WakeNoted {
                task: cx.waker().clone(),
                slices: Arc::clone(&counted),
                noted: Arc::clone(&noted),
            }));
            Pin::new(&mut stream).poll_read(&mut Context::from_waker(&waker), &mut byte)
        })
        .await
        .is_ok_and(|read| read == 1)
        {
            if read.send(counted.load(Ordering::SeqCst)).is_err() {
                break;
            }
        }
    }));
    let mut peer = std::net::TcpStream::connect(port.recv().unwrap()).unwrap();
    // Nothing is sent back, so without this a byte can be held until a delayed acknowledgement of the one before.
    peer.set_nodelay(true).unwrap();
    // One byte first, so that the connection is accepted and being read before anything computes.
    peer.write_all(b"x").unwrap();
    seen.recv_timeout(Duration::from_secs(10)).unwrap();
    let computing: Vec<_> = (0..4 * WORKERS)
        .map(|_| {
            let (slices, done) = (Arc::clone(&slices), Arc::clone(&done));
            runtime.handle().spawn(async move {
                while !done.load(Ordering::Acquire) {
                    let began = std::time::Instant::now();
                    while began.elapsed() < Duration::from_micros(200) {
                        std::hint::spin_loop();
                    }
                    slices.fetch_add(1, Ordering::SeqCst);
                    let mut yielded = false;
                    poll_fn(|cx| {
                        if yielded {
                            return Poll::Ready(());
                        }
                        yielded = true;
                        cx.waker().wake_by_ref();
                        Poll::Pending
                    })
                    .await;
                }
            })
        })
        .collect();
    let mut delays = Delays::default();
    for turn in 0..20 {
        // At a different point of the workers' turns each time.
        thread::sleep(Duration::from_millis(3 + 7 * (turn % 5)));
        let before = slices.load(Ordering::SeqCst);
        peer.write_all(b"x").unwrap();
        let Ok(at) = seen.recv_timeout(Duration::from_secs(2)) else {
            delays = Delays {
                woken: vec![0],
                queued: vec![usize::MAX],
                read: vec![usize::MAX],
            };
            break;
        };
        // A wake from before the byte was sent counts as one at the send.
        let woke = woken.load(Ordering::SeqCst).max(before);
        delays.woken.push(woke - before);
        delays.queued.push(at.saturating_sub(woke));
        delays.read.push(at.saturating_sub(before));
    }
    done.store(true, Ordering::Release);
    runtime.block_on(async {
        for task in computing {
            task.await.unwrap();
        }
    });
    delays
}

/// Turns of about a millisecond, with a task of the shared queue let in ahead of each task that yields.
fn short_turns() -> Turns {
    Turns {
        turn: Some(Turn::Adaptive(Duration::from_millis(1))),
        admit_shared: true,
    }
}

/// Twice what two workers run in a turn of [`short_turns`] and well under what they run in one of 200 tasks.
const SOON: usize = 40;

fn read_soon(driver: Driver, turns: Turns) {
    let delays = slices_before_a_read(&runtime_taking(driver, 2, turns));
    let (middle, most) = middle_and_most(&delays.read);
    assert!(
        middle <= SOON,
        "{}: a byte typically waited for {middle} slices to run, and at most {most}; typically {} before the wake and {} \
         queued",
        driver.name(),
        middle_and_most(&delays.woken).0,
        middle_and_most(&delays.queued).0,
    );
}

#[test]
fn a_socket_is_read_while_every_worker_computes() {
    for driver in [Driver::Reactor, Driver::Mio, Driver::MioFew] {
        read_soon(driver, short_turns());
    }
}

#[test]
#[ignore = "open: unless asked, a turn is 200 tasks and a yielding task stays ahead of the shared queue"]
fn a_socket_is_read_while_every_worker_computes_by_default() {
    for driver in [Driver::Reactor, Driver::Mio, Driver::MioFew] {
        read_soon(driver, Turns::default());
    }
}

/// Not a check: prints what [`slices_before_a_read`] counts under each turn, placement of yielding tasks and driver.
#[test]
#[ignore = "a measurement, printed: run alone with --release -- --ignored --nocapture"]
fn slices_before_a_read_under_each_setting() {
    let millisecond = Duration::from_millis(1);
    let turns = [
        ("tasks:200", None),
        ("tasks:20", Some(Turn::Tasks(20))),
        ("elapsed:1000", Some(Turn::Elapsed(millisecond))),
        ("adaptive:1000", Some(Turn::Adaptive(millisecond))),
    ];
    println!(
        "turn\tyielded\tdriver\twoken_median\twoken_max\tqueued_median\tqueued_max\tread_median\tread_max"
    );
    for (name, turn) in turns {
        for admit_shared in [false, true] {
            for driver in [Driver::Reactor, Driver::Mio, Driver::MioFew] {
                let settings = Turns { turn, admit_shared };
                let delays = slices_before_a_read(&runtime_taking(driver, 2, settings));
                let yielded = if admit_shared { "admit-shared" } else { "own" };
                let mut line = format!("{name}\t{yielded}\t{}", driver.name());
                for counts in [&delays.woken, &delays.queued, &delays.read] {
                    let (middle, most) = middle_and_most(counts);
                    line += &format!("\t{middle}\t{most}");
                }
                println!("{line}");
            }
        }
    }
}

#[test]
fn a_turn_is_named_by_its_kind_and_a_count() {
    let millisecond = Duration::from_millis(1);
    assert_eq!(parse_turn("tasks:64"), Some(Turn::Tasks(64)));
    assert_eq!(parse_turn("elapsed:1000"), Some(Turn::Elapsed(millisecond)));
    assert_eq!(
        parse_turn("adaptive:1000"),
        Some(Turn::Adaptive(millisecond))
    );
    for refused in [
        "tasks",
        "tasks:0",
        "tasks:-1",
        "elapsed:1ms",
        "slices:4",
        "",
    ] {
        assert_eq!(parse_turn(refused), None, "{refused:?}");
    }
}
