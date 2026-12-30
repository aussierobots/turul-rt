//! What a runtime on a reactor of its own holds on to, and lets go of.

use std::future::{Future, poll_fn};
use std::io::{self, Write};
use std::net::SocketAddr;
use std::pin::{Pin, pin};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::task::{Context, Poll, Wake, Waker};
use std::thread;
use std::time::Duration;
use turul_rt_core::{BlockingLimits, TaskClass};

use futures_io::AsyncRead;

use crate::driving::{Source, Tuning};

use crate::net::{Lookups, TcpListener, TcpStream, resolve};
use crate::{
    Driver, NextTask, Options, Preset, Profile, Runtime, Scheduler, Settled, Summon, Turn, Turns,
};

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
        Scheduler::WorkerLocalHandoff.engine_with(workers, turns),
        driver,
        workers,
        Tuning::default(),
        Lookups::default(),
        super::Side::default(),
        BlockingLimits::default(),
    )
    .unwrap()
}

#[test]
fn a_connections_task_is_owned_by_the_worker_whose_reactor_has_its_socket() {
    const WORKERS: usize = 3;
    const PATIENCE: Duration = Duration::from_secs(5);
    for scheduler in [Scheduler::Owned, Scheduler::OwnedLending] {
        let runtime = Runtime::start(
            scheduler.engine_with(WORKERS, Turns::default()),
            Driver::MioPerWorker,
            WORKERS,
            Tuning::default(),
            Lookups::default(),
            super::Side::default(),
            BlockingLimits::default(),
        )
        .unwrap();
        let (bound, address) = mpsc::channel();
        let (answer, answers) = mpsc::channel();
        let (handle, sockets) = (runtime.handle(), Arc::clone(&runtime.sockets));
        // The accepting is a task's, as a server's is.
        drop(runtime.handle().spawn(async move {
            let listener = TcpListener::bind(([127, 0, 0, 1], 0).into()).await.unwrap();
            bound.send(listener.local_addr().unwrap()).unwrap();
            for _ in 0..2 * WORKERS {
                let (stream, _) = listener.accept().await.unwrap();
                let (sockets, answer) = (Arc::clone(&sockets), answer.clone());
                drop(handle.spawn(async move {
                    let reactor = stream.reactor().unwrap();
                    let has = (0..WORKERS)
                        .find(|&at| Arc::ptr_eq(&sockets.reactor_of(at).unwrap(), reactor))
                        .unwrap();
                    let worker = thread::current().name().map(str::to_owned);
                    answer
                        .send((worker, format!("turul-rt-native-{has}")))
                        .unwrap();
                }));
            }
        }));
        let address = address.recv_timeout(PATIENCE).unwrap();
        // One at a time: two tasks waiting for a worker would let another borrow one, which lending is for.
        let mut clients = Vec::new();
        for _ in 0..2 * WORKERS {
            clients.push(std::net::TcpStream::connect(address).unwrap());
            let (worker, has) = answers.recv_timeout(PATIENCE).unwrap();
            assert_eq!(worker, Some(has), "{}", scheduler.name());
        }
    }
}

#[test]
fn a_dropped_runtime_releases_its_reactor() {
    for driver in [
        Driver::Mio,
        Driver::MioPerWorker,
        Driver::MioFew,
        Driver::MioFewShare,
    ] {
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
    for driver in [
        Driver::Mio,
        Driver::MioPerWorker,
        Driver::MioFew,
        Driver::MioFewShare,
    ] {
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
    for driver in [
        Driver::Mio,
        Driver::MioPerWorker,
        Driver::MioFew,
        Driver::MioFewShare,
    ] {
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
    for driver in [
        Driver::Mio,
        Driver::MioPerWorker,
        Driver::MioFew,
        Driver::MioFewShare,
    ] {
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
        fresh_first: None,
        steal_half: true,
        slot: None,
        newest: false,
    }
}

/// Twice what two workers run in a turn of [`short_turns`] and well under what they run in one of 200 tasks.
const SOON: usize = 40;

fn read_soon(driver: Driver, turns: Turns) {
    read_within(&runtime_taking(driver, 2, turns), driver.name());
}

/// Checks that `runtime`, of two workers, reads a socket soon while both compute.
fn read_within(runtime: &Runtime, what: &str) {
    let delays = slices_before_a_read(runtime);
    let (middle, most) = middle_and_most(&delays.read);
    assert!(
        middle <= SOON,
        "{}: a byte typically waited for {middle} slices to run, and at most {most}; typically {} before the wake and {} \
         queued",
        what,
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
fn a_socket_is_read_while_every_worker_computes_by_default() {
    let runtime = Runtime::settled_by(Options::new(), 2, &|_| Ok(None)).unwrap();
    read_within(&runtime, "the defaults");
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
                let settings = Turns {
                    turn,
                    admit_shared,
                    fresh_first: None,
                    steal_half: false,
                    slot: None,
                    newest: false,
                };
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
    assert_eq!(Turn::parse("tasks:64"), Some(Turn::Tasks(64)));
    assert_eq!(
        Turn::parse("elapsed:1000"),
        Some(Turn::Elapsed(millisecond))
    );
    assert_eq!(
        Turn::parse("adaptive:1000"),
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
        assert_eq!(Turn::parse(refused), None, "{refused:?}");
    }
}

/// What `options` come to for a runtime of `workers` threads where the environment holds `set` and nothing else.
fn settled(options: Options, workers: usize, set: &[(&str, &str)]) -> io::Result<Settled> {
    options.settle(workers, &|name: &str| {
        Ok(set
            .iter()
            .find(|(variable, _)| *variable == name)
            .map(|(_, value)| (*value).to_owned()))
    })
}

#[test]
fn a_runtime_shows_the_settings_in_force_not_those_asked_for() {
    let shown = |options: Options, workers: usize, set: &[(&str, &str)]| {
        let runtime = Runtime::settled_by(options, workers, &|name: &str| {
            Ok(set
                .iter()
                .find(|(variable, _)| *variable == name)
                .map(|(_, value)| (*value).to_owned()))
        })
        .expect("a runtime");
        move |name: &str| {
            let settings = runtime.settings();
            let found = settings.into_iter().find(|(key, _)| *key == name);
            found.unwrap_or_else(|| panic!("no {name}")).1
        }
    };
    // A variable for worker threads is passed over where there are none.
    let current = shown(
        Options::new(),
        0,
        &[("TURUL_RT_NATIVE_COMPUTE_WORKERS", "2")],
    );
    assert_eq!(current("workers"), "0");
    assert_eq!(current("compute_workers"), "0");
    let pools = shown(
        Options::new(),
        3,
        &[
            ("TURUL_RT_NATIVE_COMPUTE_WORKERS", "2"),
            ("TURUL_RT_NATIVE_COMPUTE_LENDING", "1"),
            ("TURUL_RT_NATIVE_CONTROL_WORKERS", "1"),
        ],
    );
    assert_eq!(pools("compute_workers"), "2");
    assert_eq!(pools("compute_lending"), "1");
    assert_eq!(pools("control_workers"), "1");
    let asked = shown(Options::new(), 2, &[("TURUL_RT_NATIVE_TURN", "tasks:7")]);
    assert_eq!(asked("turn"), "tasks:7");
    let elapsed = Turn::Elapsed(Duration::from_micros(250));
    assert_eq!(
        shown(Options::new().turn(elapsed), 2, &[])("turn"),
        "elapsed:250"
    );
    // A driver without a watcher has no watcher's settings in force.
    let reactor = shown(Options::new().driver(Driver::Reactor), 2, &[]);
    assert_eq!(reactor("watch_period_us"), "-");
    assert_eq!(reactor("summon"), "-");
    assert_eq!(reactor("busy_events"), "-");
}

#[test]
fn a_variable_settles_as_the_same_setting_made_in_code() {
    let cases = [
        (
            Options::new().scheduler(Scheduler::WorkerLocal),
            ("TURUL_RT_NATIVE_CANDIDATE", "worker-local"),
        ),
        (
            Options::new().driver(Driver::Mio),
            ("TURUL_RT_NATIVE_DRIVER", "mio"),
        ),
        (
            Options::new().turn(Turn::Tasks(64)),
            ("TURUL_RT_NATIVE_TURN", "tasks:64"),
        ),
        (
            Options::new().admit_shared(false),
            ("TURUL_RT_NATIVE_YIELDED", "own"),
        ),
        (
            Options::new().watch_period(Duration::from_micros(250)),
            ("TURUL_RT_NATIVE_WATCH", "250"),
        ),
        (
            Options::new().summon(Summon::Never),
            ("TURUL_RT_NATIVE_SUMMON", "never"),
        ),
        (
            Options::new().fresh_first(4),
            ("TURUL_RT_NATIVE_FRESH_FIRST", "4"),
        ),
        (
            Options::new().profile(Profile::MixedCompute),
            ("TURUL_RT_NATIVE_PROFILE", "mixed-compute"),
        ),
    ];
    let parts = |options, set: &[(&str, &str)]| {
        let chosen = settled(options, 2, set).expect("they apply together");
        (
            chosen.scheduler,
            chosen.driver,
            chosen.turns.turn,
            chosen.turns.admit_shared,
            chosen.turns.fresh_first,
            chosen.tuning,
        )
    };
    let default = parts(Options::new(), &[]);
    for (in_code, named) in cases {
        let chosen = parts(in_code, &[]);
        assert_ne!(chosen, default, "{}", named.0);
        assert_eq!(parts(Options::new(), &[named]), chosen, "{}", named.0);
    }
}

fn choices(
    options: Options,
    workers: usize,
    set: &[(&str, &str)],
) -> (Scheduler, Driver, Option<Turn>, bool) {
    let chosen = settled(options, workers, set).expect("they apply together");
    let Turns {
        turn, admit_shared, ..
    } = chosen.turns;
    (chosen.scheduler, chosen.driver, turn, admit_shared)
}

const MILLISECOND: Turn = Turn::Adaptive(Duration::from_millis(1));

#[test]
fn with_nothing_said_a_runtime_has_the_default_settings() {
    let few = if cfg!(unix) {
        Driver::MioFew
    } else {
        Driver::Reactor
    };
    let handoff = Scheduler::WorkerLocalHandoff;
    assert_eq!(
        choices(Options::new(), 4, &[]),
        (handoff, few, Some(MILLISECOND), true)
    );
    assert_eq!(
        choices(Options::new(), 0, &[]),
        (handoff, Driver::Reactor, Some(MILLISECOND), false)
    );
    // The reference has neither turn nor admission, and owned tasks have no shared queue to admit from.
    assert_eq!(
        choices(Scheduler::Reference.into(), 4, &[]),
        (Scheduler::Reference, Driver::Reactor, None, false)
    );
    assert_eq!(
        choices(Scheduler::Owned.into(), 4, &[]),
        (Scheduler::Owned, few, Some(MILLISECOND), false)
    );
}

#[test]
fn code_comes_before_a_variable_and_a_variable_before_the_default() {
    let set = [
        ("TURUL_RT_NATIVE_CANDIDATE", "worker-local"),
        ("TURUL_RT_NATIVE_DRIVER", "park"),
        ("TURUL_RT_NATIVE_TURN", "tasks:64"),
        ("TURUL_RT_NATIVE_YIELDED", "own"),
    ];
    assert_eq!(
        choices(Options::new(), 2, &set),
        (
            Scheduler::WorkerLocal,
            Driver::Park,
            Some(Turn::Tasks(64)),
            false
        )
    );
    let in_code = Options::new()
        .scheduler(Scheduler::Borrowed)
        .driver(Driver::Mio)
        .turn(Turn::Tasks(7))
        .admit_shared(true);
    assert_eq!(
        choices(in_code, 2, &set),
        (Scheduler::Borrowed, Driver::Mio, Some(Turn::Tasks(7)), true)
    );
    // A variable code has overridden is not even read, so what it holds does not matter.
    assert!(settled(in_code, 2, &[("TURUL_RT_NATIVE_TURN", "nonsense")]).is_ok());
    assert!(settled(Options::new(), 2, &[("TURUL_RT_NATIVE_TURN", "nonsense")]).is_err());
}

#[test]
fn a_setting_made_in_code_that_cannot_apply_is_refused() {
    let reference = Options::new().scheduler(Scheduler::Reference);
    for (options, workers) in [
        (reference.turn(MILLISECOND), 2),
        (reference.admit_shared(true), 2),
        (
            Options::new()
                .scheduler(Scheduler::Owned)
                .admit_shared(true),
            2,
        ),
        (Options::new().scheduler(Scheduler::Owned), 0),
        (Options::new().scheduler(Scheduler::WorkerLocalHandoff), 0),
        (Options::new().scheduler(Scheduler::BorrowedSlots), 0),
        (reference.driver(Driver::ReactorHome), 2),
        (Options::new().turn(Turn::Tasks(0)), 2),
        (Options::new().turn(Turn::Adaptive(Duration::ZERO)), 2),
        (Options::new().admit_shared(true), 0),
        (Options::new().driver(Driver::MioFew), 0),
        (Options::new().driver(Driver::Park), 0),
    ] {
        let refused = settled(options, workers, &[]).err();
        assert_eq!(
            refused.map(|error| error.kind()),
            Some(io::ErrorKind::InvalidInput),
            "{options:?} with {workers} workers"
        );
    }
    // Turning a thing off where it cannot be on asks for nothing.
    assert!(settled(reference.admit_shared(false), 2, &[]).is_ok());
    assert!(settled(Options::new().driver(Driver::Reactor), 0, &[]).is_ok());
    assert!(settled(Options::new().scheduler(Scheduler::WorkerLocal), 0, &[]).is_ok());
    // A variable asking for a driver the reference cannot use is passed over only when code chose the scheduler.
    let home = [("TURUL_RT_NATIVE_DRIVER", "reactor-home")];
    assert_eq!(
        settled(reference, 2, &home)
            .map(|chosen| chosen.driver)
            .ok(),
        Some(Driver::Reactor)
    );
    let both = [("TURUL_RT_NATIVE_CANDIDATE", "reference"), home[0]];
    assert!(settled(Options::new(), 2, &both).is_err());
}

#[test]
fn variables_that_cannot_apply_together_are_refused() {
    let reference = ("TURUL_RT_NATIVE_CANDIDATE", "reference");
    let owned = ("TURUL_RT_NATIVE_CANDIDATE", "owned");
    let turn = ("TURUL_RT_NATIVE_TURN", "tasks:64");
    let admit = ("TURUL_RT_NATIVE_YIELDED", "admit-shared");
    let watch = ("TURUL_RT_NATIVE_WATCH", "250");
    let summon = ("TURUL_RT_NATIVE_SUMMON", "never");
    for set in [
        [reference, turn],
        [reference, admit],
        [owned, admit],
        [reference, watch],
        [reference, summon],
    ] {
        assert!(settled(Options::new(), 2, &set).is_err(), "{set:?}");
    }
    // Where code chose the scheduler, a variable that does not fit it is passed over.
    for scheduler in [Scheduler::Reference, Scheduler::Owned] {
        assert!(settled(scheduler.into(), 2, &[turn, admit]).is_ok());
    }
    assert!(settled(Scheduler::Reference.into(), 2, &[watch, summon]).is_ok());
}

#[test]
fn a_variable_about_workers_is_passed_over_by_a_runtime_without_them() {
    let set = [
        ("TURUL_RT_NATIVE_CANDIDATE", "owned-lending"),
        ("TURUL_RT_NATIVE_DRIVER", "mio-few"),
    ];
    assert_eq!(
        choices(Options::new(), 0, &set),
        (
            Scheduler::OwnedLending,
            Driver::Reactor,
            Some(MILLISECOND),
            false
        )
    );
}

#[test]
fn a_bounded_look_applies_to_every_mio_driver_and_its_wake_up_to_the_watched_ones() {
    let on = |driver| {
        Options::new()
            .scheduler(Scheduler::WorkerLocalHandoff)
            .driver(driver)
    };
    let bounded: &[_] = &[
        ("TURUL_RT_NATIVE_BUSY_EVENTS", "32"),
        ("TURUL_RT_NATIVE_BUSY_WAKE", "no"),
    ];
    for driver in [
        Driver::Mio,
        Driver::MioPerWorker,
        Driver::MioFew,
        Driver::MioFewShare,
    ] {
        let code = settled(on(driver).busy_events(8), 2, &[]).map(|chosen| chosen.tuning);
        assert_eq!(code.unwrap().busy_events, Some(8), "{}", driver.name());
        let tuning = settled(on(driver), 2, bounded).unwrap().tuning;
        assert_eq!(tuning.busy_events, Some(32), "{}", driver.name());
        // Where no driver is watched there is no wake-up to leave out, so a variable is passed over.
        assert_eq!(tuning.busy_wake, !driver.watched(), "{}", driver.name());
        let set = settled(on(driver).busy_events(8).busy_wake(false), 2, &[]);
        assert_eq!(set.is_ok(), driver.watched(), "{}", driver.name());
    }
}

#[test]
fn the_lookup_limits_are_set_in_code_or_by_variable() {
    let set: &[_] = &[
        ("TURUL_RT_NATIVE_MAX_DNS_LOOKUPS", "8"),
        ("TURUL_RT_NATIVE_MAX_WAITING_DNS_LOOKUPS", "16"),
    ];
    let limits = |options: Options, set| {
        settled(options, 2, set).map(|chosen| (chosen.dns_lookups, chosen.dns_waiting))
    };
    assert_eq!(limits(Options::new(), set).unwrap(), (8, Some(16)));
    let code = Options::new().max_dns_lookups(2).max_waiting_dns_lookups(0);
    assert_eq!(limits(code, set).unwrap(), (2, Some(0)));
    let none: &[_] = &[("TURUL_RT_NATIVE_MAX_DNS_LOOKUPS", "0")];
    assert!(limits(Options::new(), none).is_err());
}

#[test]
fn a_next_task_slot_is_set_in_code_or_by_variable_on_the_schedulers_it_fits() {
    let slot = |options: Options, set| {
        settled(options, 2, set).map(|chosen| (chosen.turns.slot, chosen.turns.newest))
    };
    let private: &[_] = &[
        ("TURUL_RT_NATIVE_NEXT_TASK_SLOT", "private"),
        ("TURUL_RT_NATIVE_NEXT_TASK_NEWEST", "yes"),
    ];
    assert_eq!(slot(Options::new(), &[]).unwrap(), (None, false));
    assert_eq!(
        slot(Options::new(), private).unwrap(),
        (Some(NextTask::Private), true)
    );
    let code = Options::new()
        .next_task_slot(NextTask::Shared)
        .next_task_newest(false);
    assert_eq!(
        slot(code, private).unwrap(),
        (Some(NextTask::Shared), false)
    );
    let local = || Options::new().scheduler(Scheduler::WorkerLocal);
    assert_eq!(
        slot(local().next_task_slot(NextTask::Shared), &[]).unwrap(),
        (Some(NextTask::Shared), false)
    );
    assert!(slot(local().next_task_slot(NextTask::Private), &[]).is_err());
    // A variable is for every runtime of the process: where code chose a scheduler it does not fit, it is passed over.
    assert_eq!(slot(local(), private).unwrap(), (None, false));
    // A scheduler with a slot of its own takes the newest too, and has no other slot to be given.
    let slots = || Options::new().scheduler(Scheduler::WorkerLocalSlots);
    assert_eq!(
        slot(slots().next_task_newest(true), &[]).unwrap(),
        (None, true)
    );
    assert!(slot(slots().next_task_slot(NextTask::Shared), &[]).is_err());
    assert!(slot(Options::new().next_task_newest(true), &[]).is_err());
    let without: &[_] = &[("TURUL_RT_NATIVE_NEXT_TASK_NEWEST", "yes")];
    assert!(slot(Options::new(), without).is_err());
    let unknown: &[_] = &[("TURUL_RT_NATIVE_NEXT_TASK_SLOT", "mine")];
    assert!(slot(Options::new(), unknown).is_err());
}

#[test]
fn a_runtime_with_a_next_task_slot_runs_what_its_tasks_spawn() {
    for (slot, newest) in [
        (NextTask::Shared, true),
        (NextTask::Private, false),
        (NextTask::Private, true),
    ] {
        // Named, so that the suite can run under another scheduler's variable.
        let options = Options::new()
            .scheduler(Scheduler::WorkerLocalHandoff)
            .next_task_slot(slot)
            .next_task_newest(newest);
        let runtime = Runtime::multi_thread_with(options, 2).expect("the settings apply");
        let handle = runtime.handle().clone();
        let total = runtime.block_on(async move {
            let parents: Vec<_> = (0..50)
                .map(|parent| {
                    let inner = handle.clone();
                    handle.spawn(async move {
                        let first = inner.spawn(async move { parent });
                        let second = inner.spawn(async { 1 });
                        first.await.unwrap() + second.await.unwrap()
                    })
                })
                .collect();
            let mut total = 0;
            for parent in parents {
                total += parent.await.unwrap();
            }
            total
        });
        assert_eq!(total, (0..50).sum::<usize>() + 50, "{slot:?} {newest}");
    }
}

#[test]
fn half_stealing_is_set_in_code_or_by_variable_where_workers_steal() {
    let half: &[_] = &[("TURUL_RT_NATIVE_STEAL", "half")];
    let steals =
        |options: Options, set| settled(options, 2, set).map(|chosen| chosen.turns.steal_half);
    let one: &[_] = &[("TURUL_RT_NATIVE_STEAL", "one")];
    // Half is the default wherever workers steal, and `balanced` named in code holds it against any variable.
    assert!(steals(Options::new(), &[]).unwrap());
    assert!(steals(Options::new().scheduler(Scheduler::WorkerLocal), &[]).unwrap());
    assert!(steals(Options::new().profile(Profile::Balanced), one).unwrap());
    assert!(steals(Options::new(), half).unwrap());
    // One task a steal stays a choice, in code or by variable, and code comes first.
    assert!(!steals(Options::new(), one).unwrap());
    assert!(!steals(Options::new().steal_half(false), half).unwrap());
    assert!(steals(Options::new().steal_half(true), one).unwrap());
    // The other profiles say one task, and the variable beside a profile named by variable overrides it.
    for profile in [Profile::MixedCompute, Profile::IoResponsive] {
        assert!(!steals(Options::new().profile(profile), half).unwrap());
    }
    let named_and_half: &[_] = &[
        ("TURUL_RT_NATIVE_PROFILE", "mixed-compute"),
        ("TURUL_RT_NATIVE_STEAL", "half"),
    ];
    assert!(steals(Options::new(), named_and_half).unwrap());
    assert!(!steals(Options::new().scheduler(Scheduler::Owned), &[]).unwrap());
    assert!(!settled(Options::new(), 0, &[]).unwrap().turns.steal_half);
    let owned = || Options::new().scheduler(Scheduler::Owned);
    assert!(steals(owned().steal_half(true), &[]).is_err());
    // A variable is for every runtime of the process: where code chose a scheduler that does not steal, it is passed
    // over.
    assert!(!steals(owned(), half).unwrap());
}

#[test]
fn the_watcher_period_and_the_second_wake_up_are_set_in_code_or_by_variable() {
    let few = |options: Options| {
        options
            .scheduler(Scheduler::WorkerLocalHandoff)
            .driver(Driver::MioFew)
    };
    let settled = |options: Options, set: &'static [(&str, &str)]| {
        options.settle(2, &move |name| {
            Ok(set
                .iter()
                .find(|(n, _)| *n == name)
                .map(|(_, v)| (*v).to_owned()))
        })
    };
    let tuning = |options, set| settled(options, set).unwrap().tuning;
    assert_eq!(tuning(few(Options::new()), &[]), Tuning::default());
    let set: &[_] = &[
        ("TURUL_RT_NATIVE_WATCH", "250"),
        ("TURUL_RT_NATIVE_SUMMON", "never"),
    ];
    let chosen = tuning(few(Options::new()), set);
    assert_eq!(chosen.watch_period, Duration::from_micros(250));
    assert_eq!(chosen.summon, Summon::Never);
    let code = few(Options::new())
        .watch_period(Duration::from_millis(2))
        .summon(Summon::Any);
    let chosen = tuning(code, set);
    assert_eq!(chosen.watch_period, Duration::from_millis(2));
    assert_eq!(chosen.summon, Summon::Any);
    assert!(settled(few(Options::new()).watch_period(Duration::ZERO), &[]).is_err());
    let bounded: &[_] = &[
        ("TURUL_RT_NATIVE_BUSY_EVENTS", "32"),
        ("TURUL_RT_NATIVE_BUSY_WAKE", "no"),
    ];
    assert!(!tuning(few(Options::new()), bounded).busy_wake);
    assert!(tuning(few(Options::new()).busy_wake(true), bounded).busy_wake);
    assert!(settled(few(Options::new()).busy_wake(false), &[]).is_err());
    let bounded: &[_] = &[("TURUL_RT_NATIVE_BUSY_EVENTS", "32")];
    assert_eq!(tuning(few(Options::new()), bounded).busy_events, Some(32));
    let code = few(Options::new()).busy_events(8);
    assert_eq!(tuning(code, bounded).busy_events, Some(8));
    assert!(settled(few(Options::new()).busy_events(0), &[]).is_err());
    let unpolled = Options::new().driver(Driver::Reactor).busy_events(8);
    assert!(settled(unpolled, &[]).is_err());
    let passed_over = Options::new().driver(Driver::Reactor);
    assert_eq!(tuning(passed_over, bounded).busy_events, None);
    let other = Options::new().driver(Driver::Mio).summon(Summon::Never);
    assert!(settled(other, &[]).is_err());
    // A variable is for every runtime of the process: where code chose another driver it is passed over, and variables
    // that contradict each other are an error, as is one not understood.
    assert!(settled(Options::new().driver(Driver::Mio), set).is_ok());
    let both: &[_] = &[
        ("TURUL_RT_NATIVE_DRIVER", "mio"),
        ("TURUL_RT_NATIVE_WATCH", "250"),
    ];
    assert!(settled(Options::new(), both).is_err());
    let bad: &[_] = &[("TURUL_RT_NATIVE_SUMMON", "maybe")];
    assert!(settled(Options::new().driver(Driver::Mio), bad).is_err());
}

#[test]
fn a_long_watcher_period_does_not_hold_up_shutdown() {
    let options = Options::new()
        .driver(Driver::MioFew)
        .watch_period(Duration::from_secs(3600));
    let runtime = Runtime::multi_thread_with(options, 2).unwrap();
    // Long enough for a watcher to be in its period.
    runtime.block_on(async { async_io::Timer::after(Duration::from_millis(50)).await });
    drop(runtime);
}

#[test]
fn a_turn_summons_by_how_many_tasks_it_woke() {
    for (summon, woken) in [
        (Summon::Never, [false, false, false]),
        (Summon::Several, [false, false, true]),
        (Summon::Any, [false, true, true]),
    ] {
        assert_eq!(
            [0, 1, 2].map(|n| summon.after(n)),
            woken,
            "{}",
            summon.name()
        );
        assert_eq!(Summon::parse(summon.name()), Some(summon));
    }
}

#[test]
fn woken_ahead_of_yielded_is_set_in_code_or_by_variable_and_only_for_the_hand_off() {
    let settled = |options: Options, set: &'static [(&str, &str)]| {
        options.settle(2, &move |name| {
            Ok(set
                .iter()
                .find(|(n, _)| *n == name)
                .map(|(_, v)| (*v).to_owned()))
        })
    };
    let waits = |options, set| settled(options, set).unwrap().turns.fresh_first;
    let set: &[_] = &[("TURUL_RT_NATIVE_FRESH_FIRST", "4")];
    assert_eq!(waits(Options::new(), &[]), None);
    assert_eq!(waits(Options::new(), set), Some(4));
    assert_eq!(waits(Options::new().fresh_first(7), set), Some(7));
    assert!(settled(Options::new().fresh_first(0), &[]).is_err());
    assert!(settled(Options::new(), &[("TURUL_RT_NATIVE_FRESH_FIRST", "0")]).is_err());
    let other = Options::new().scheduler(Scheduler::WorkerLocal);
    assert!(settled(other.fresh_first(2), &[]).is_err());
    assert_eq!(waits(other, set), None);
    let both: &[_] = &[
        ("TURUL_RT_NATIVE_CANDIDATE", "worker-local"),
        ("TURUL_RT_NATIVE_FRESH_FIRST", "4"),
    ];
    assert!(settled(Options::new(), both).is_err());
}

#[test]
fn a_profiles_bound_on_yielded_tasks_is_passed_over_where_the_scheduler_has_none() {
    fn bounded(profile: Profile) -> Option<Preset> {
        profile.preset().map(|preset| Preset {
            fresh_first: Some(4),
            ..preset
        })
    }
    let waits = |scheduler| {
        Options::new()
            .profile(Profile::MixedCompute)
            .scheduler(scheduler)
            .settle_with(2, &|_| Ok(None), bounded)
            .unwrap()
            .turns
            .fresh_first
    };
    assert_eq!(waits(Scheduler::WorkerLocalHandoff), Some(4));
    assert_eq!(waits(Scheduler::WorkerLocal), None);
}

#[test]
fn a_profile_fills_in_what_neither_code_nor_a_variable_says() {
    type Variables = &'static [(&'static str, &'static str)];
    let settled = |options: Options, workers, set: Variables| {
        options.settle(workers, &move |name| {
            Ok(set
                .iter()
                .find(|(n, _)| *n == name)
                .map(|(_, v)| (*v).to_owned()))
        })
    };
    let turn = |options, set| settled(options, 2, set).unwrap().turns.turn;
    let micros = |n| Some(Turn::Adaptive(Duration::from_micros(n)));
    let in_code = Options::new().profile(Profile::MixedCompute);
    let named: Variables = &[("TURUL_RT_NATIVE_PROFILE", "mixed-compute")];
    assert_eq!(turn(Options::new(), &[]), micros(1000));
    assert_eq!(turn(Options::new(), named), micros(50));
    assert_eq!(turn(in_code, &[]), micros(50));

    // A setting made in code overrides the profile named in code.
    let longer = Turn::Adaptive(Duration::from_micros(250));
    assert_eq!(turn(in_code.turn(longer), &[]), micros(250));
    // No variable changes a profile named in code, whatever it says.
    let other: Variables = &[
        ("TURUL_RT_NATIVE_SUMMON", "never"),
        ("TURUL_RT_NATIVE_CANDIDATE", "worker-local"),
        ("TURUL_RT_NATIVE_TURN", "tasks:64"),
        ("TURUL_RT_NATIVE_FRESH_FIRST", "4"),
        ("TURUL_RT_NATIVE_DRIVER", "park"),
        ("TURUL_RT_NATIVE_YIELDED", "own"),
        ("TURUL_RT_NATIVE_WATCH", "250"),
        ("TURUL_RT_NATIVE_PROFILE", "nonsense"),
    ];
    let chosen = settled(in_code, 2, other).unwrap();
    assert_eq!(chosen.scheduler, Scheduler::WorkerLocalSlots);
    assert_eq!(chosen.turns.turn, micros(50));
    assert_eq!(chosen.turns.fresh_first, None);
    assert_eq!(chosen.tuning.summon, Summon::Several);
    assert_eq!(chosen.driver, Driver::MioFew);
    assert!(chosen.turns.admit_shared);
    assert_eq!(chosen.tuning.watch_period, Duration::from_millis(1));
    // Naming the general default in code is complete too.
    let balanced = Options::new().profile(Profile::Balanced);
    assert_eq!(turn(balanced, other), micros(1000));
    // A setting made in code overrides the profile that a variable names.
    assert_eq!(turn(Options::new().turn(longer), named), micros(250));
    // A variable overrides the profile that a variable names.
    let overridden: Variables = &[
        ("TURUL_RT_NATIVE_PROFILE", "mixed-compute"),
        ("TURUL_RT_NATIVE_TURN", "adaptive:250"),
    ];
    assert_eq!(turn(Options::new(), overridden), micros(250));

    // What of a profile does not fit what was chosen is passed over.
    let other_driver: Variables = &[
        ("TURUL_RT_NATIVE_PROFILE", "mixed-compute"),
        ("TURUL_RT_NATIVE_DRIVER", "mio"),
    ];
    assert!(settled(Options::new(), 2, other_driver).is_ok());
    assert!(settled(in_code.scheduler(Scheduler::Reference), 2, &[]).is_ok());
    let absent: Variables = &[("TURUL_RT_NATIVE_PROFILE", "io-responsive-9")];
    assert!(settled(Options::new(), 2, absent).is_err());
    // Without worker threads it is refused from code and passed over from a variable.
    assert!(settled(in_code, 0, &[]).is_err());
    assert!(settled(Options::new(), 0, named).is_ok());
}

/// The settings each profile holds, as the variables that set them one at a time. What this does not name is the
/// default.
const HELD: &[(&str, &[(&str, &str)])] = &[
    ("balanced", &[]),
    (
        "mixed-compute",
        &[
            ("TURUL_RT_NATIVE_CANDIDATE", "worker-local-slots"),
            ("TURUL_RT_NATIVE_TURN", "adaptive:50"),
            ("TURUL_RT_NATIVE_STEAL", "one"),
        ],
    ),
    (
        "io-responsive",
        &[
            ("TURUL_RT_NATIVE_CANDIDATE", "worker-local-slots"),
            ("TURUL_RT_NATIVE_TURN", "tasks:7"),
            ("TURUL_RT_NATIVE_BUSY_EVENTS", "32"),
            ("TURUL_RT_NATIVE_STEAL", "one"),
        ],
    ),
];

#[cfg(unix)]
#[test]
fn each_profile_holds_the_settings_listed_for_its_name() {
    let settled = |options: Options, set: &[(&str, &str)]| {
        options
            .settle(4, &|name| {
                Ok(set
                    .iter()
                    .find(|(n, _)| *n == name)
                    .map(|(_, v)| (*v).to_owned()))
            })
            .unwrap()
    };
    let names: Vec<_> = Profile::ALL.iter().map(|profile| profile.name()).collect();
    let held: Vec<_> = HELD.iter().map(|(name, _)| *name).collect();
    assert_eq!(names, held);
    for (name, variables) in HELD {
        let profile = Profile::parse(name).unwrap();
        let by_setting = settled(Options::new(), variables);
        assert_eq!(
            settled(Options::new().profile(profile), &[]),
            by_setting,
            "{name}"
        );
        assert_eq!(
            settled(Options::new(), &[("TURUL_RT_NATIVE_PROFILE", name)]),
            by_setting,
            "{name}"
        );
    }
}

#[cfg(unix)]
#[test]
fn a_profiles_bound_on_a_busy_look_is_passed_over_by_a_driver_that_takes_none() {
    let profile = Profile::parse("io-responsive").unwrap();
    let in_code = Options::new().profile(profile).driver(Driver::Reactor);
    let settled = in_code.settle(2, &|_| Ok(None)).unwrap();
    assert_eq!(settled.tuning.busy_events, None);
    let variable = Options::new().profile(profile).settle(2, &|_| Ok(None));
    assert_eq!(variable.unwrap().tuning.busy_events, Some(32));
}

/// A resolver that says when it has started and returns when it is told to.
struct Held {
    release: mpsc::Sender<()>,
    lookup: Box<dyn FnOnce() -> io::Result<Vec<SocketAddr>> + Send>,
}

fn held(name: usize, started: &mpsc::Sender<usize>) -> Held {
    let (release, released) = mpsc::channel();
    let started = started.clone();
    Held {
        release,
        lookup: Box::new(move || {
            started.send(name).unwrap();
            released.recv().unwrap();
            Ok(Vec::new())
        }),
    }
}

/// Whether `future` has nothing to give yet.
fn waits<F: Future>(future: Pin<&mut F>) -> bool {
    future
        .poll(&mut Context::from_waker(Waker::noop()))
        .is_pending()
}

/// Long enough for a thread that is going to run to have run.
const PATIENCE: Duration = Duration::from_secs(10);

#[test]
fn no_more_lookups_run_at_once_than_there_are_places() {
    let lookups = Lookups::new(2, None);
    let (started, starts) = mpsc::channel();
    let [first, second, third] = [0, 1, 2].map(|name| held(name, &started));
    let mut a = pin!(resolve(&lookups, first.lookup));
    let mut b = pin!(resolve(&lookups, second.lookup));
    let mut c = pin!(resolve(&lookups, third.lookup));
    assert!(waits(a.as_mut()) && waits(b.as_mut()) && waits(c.as_mut()));
    let mut running = [
        starts.recv_timeout(PATIENCE).unwrap(),
        starts.recv_timeout(PATIENCE).unwrap(),
    ];
    running.sort_unstable();
    assert_eq!(running, [0, 1]);
    assert!(starts.recv_timeout(Duration::from_millis(100)).is_err());
    first.release.send(()).unwrap();
    async_io::block_on(a).unwrap();
    assert!(waits(c.as_mut()));
    assert_eq!(starts.recv_timeout(PATIENCE).unwrap(), 2);
    second.release.send(()).unwrap();
    third.release.send(()).unwrap();
    async_io::block_on(b).unwrap();
    async_io::block_on(c).unwrap();
}

#[test]
fn a_lookup_given_up_holds_its_place_until_the_resolver_returns() {
    let lookups = Lookups::new(1, None);
    let (started, starts) = mpsc::channel();
    let [first, second] = [0, 1].map(|name| held(name, &started));
    let mut a = Box::pin(resolve(&lookups, first.lookup));
    assert!(waits(a.as_mut()));
    assert_eq!(starts.recv_timeout(PATIENCE).unwrap(), 0);
    drop(a);
    let mut b = pin!(resolve(&lookups, second.lookup));
    assert!(waits(b.as_mut()));
    assert!(starts.recv_timeout(Duration::from_millis(100)).is_err());
    first.release.send(()).unwrap();
    second.release.send(()).unwrap();
    async_io::block_on(b).unwrap();
    assert_eq!(starts.recv_timeout(PATIENCE).unwrap(), 1);
}

/// Says whether it has been woken.
#[derive(Default)]
struct Flagged(AtomicBool);

impl Wake for Flagged {
    fn wake(self: Arc<Self>) {
        self.0.store(true, Ordering::SeqCst);
    }
}

#[test]
fn a_waiter_that_gives_up_after_its_wake_passes_the_place_on() {
    let lookups = Lookups::new(1, None);
    let (started, _starts) = mpsc::channel();
    let [first, second, third] = [0, 1, 2].map(|name| held(name, &started));
    let mut a = pin!(resolve(&lookups, first.lookup));
    let mut b = Box::pin(resolve(&lookups, second.lookup));
    let mut c = pin!(resolve(&lookups, third.lookup));
    let woken = Arc::new(Flagged::default());
    let waker = Waker::from(woken.clone());
    assert!(waits(a.as_mut()) && waits(b.as_mut()));
    assert!(
        c.as_mut()
            .poll(&mut Context::from_waker(&waker))
            .is_pending()
    );
    first.release.send(()).unwrap();
    async_io::block_on(a).unwrap();
    // The place is free, and the wake for it went to the first in line.
    assert!(!woken.0.load(Ordering::SeqCst));
    drop(b);
    assert!(woken.0.load(Ordering::SeqCst));
    third.release.send(()).unwrap();
    async_io::block_on(c).unwrap();
}

/// Whether `future` finishes within `limit`.
async fn ends_within<F: Future>(future: F, limit: Duration) -> bool {
    let mut future = pin!(future);
    let mut late = pin!(async_io::Timer::after(limit));
    poll_fn(|cx| {
        if future.as_mut().poll(cx).is_ready() {
            return Poll::Ready(true);
        }
        late.as_mut().poll(cx).map(|_| false)
    })
    .await
}

#[test]
fn a_runtimes_lookups_are_limited_and_an_ip_literal_is_not_one() {
    let runtime = Runtime::multi_thread_with(Options::new().max_dns_lookups(1), 1).unwrap();
    assert_eq!(runtime.sockets.lookups.most(), 1);
    assert_eq!(runtime.sockets.lookups.most_waiting(), None);
    let waiting = Options::new().max_waiting_dns_lookups(3);
    let bounded = Runtime::current_thread_with(waiting).unwrap();
    assert_eq!(bounded.sockets.lookups.most_waiting(), Some(3));
    let lookups = runtime.sockets.lookups.clone();
    runtime.block_on(async move {
        let listener = TcpListener::bind(([127, 0, 0, 1], 0).into()).await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let taken = lookups.place().await;
        TcpStream::connect("127.0.0.1", port).await.unwrap();
        let by_name = TcpStream::connect("localhost", port);
        assert!(!ends_within(by_name, Duration::from_millis(200)).await);
        drop(taken);
        TcpStream::connect("localhost", port).await.unwrap();
    });
}

#[test]
fn name_lookups_default_to_sixty_four_and_none_at_all_is_refused() {
    let most = |options| settled(options, 2, &[]).map(|chosen| chosen.dns_lookups);
    assert_eq!(most(Options::new()).unwrap(), 64);
    assert_eq!(most(Options::new().max_dns_lookups(3)).unwrap(), 3);
    assert!(most(Options::new().max_dns_lookups(0)).is_err());
    let current = Runtime::current_thread().unwrap();
    assert_eq!(current.sockets.lookups.most(), 64);
    let unbounded = Options::new().max_dns_lookups(usize::MAX);
    let current = Runtime::current_thread_with(unbounded).unwrap();
    assert_eq!(current.sockets.lookups.most(), usize::MAX);
}

#[test]
fn a_freed_place_goes_to_the_first_in_line_and_not_to_a_newcomer() {
    let lookups = Lookups::new(1, None);
    let held = async_io::block_on(lookups.place());
    let mut first = pin!(lookups.place());
    assert!(waits(first.as_mut()));
    drop(held);
    let mut newcomer = pin!(lookups.place());
    assert!(waits(newcomer.as_mut()));
    assert!(!waits(first.as_mut()));
}

#[test]
fn a_lookup_over_those_that_may_wait_fails_at_once_and_a_freed_place_in_the_queue_is_taken() {
    let lookups = Lookups::new(1, Some(1));
    let held = async_io::block_on(lookups.place()).unwrap();
    let mut first = Box::pin(lookups.place());
    assert!(waits(first.as_mut()));
    let refused = async_io::block_on(lookups.place()).err().unwrap();
    assert_eq!(refused.kind(), io::ErrorKind::ResourceBusy);
    // The one that gives up leaves room to wait.
    drop(first);
    let mut second = pin!(lookups.place());
    assert!(waits(second.as_mut()));
    drop(held);
    assert!(!waits(second.as_mut()));
}

#[test]
fn with_none_allowed_to_wait_a_free_place_is_still_taken() {
    let lookups = Lookups::new(1, Some(0));
    let held = async_io::block_on(lookups.place()).unwrap();
    assert!(async_io::block_on(lookups.place()).is_err());
    drop(held);
    assert!(async_io::block_on(lookups.place()).is_ok());
}

fn computing() -> Runtime {
    let mut options = Options::new().compute_workers(1);
    // The reference has no compute workers, so where the variable names it these run on a first-party scheduler.
    if std::env::var("TURUL_RT_NATIVE_CANDIDATE").is_ok_and(|named| named == "reference") {
        options = options.scheduler(Scheduler::WorkerLocal);
    }
    Runtime::multi_thread_with(options, 1).expect("starts")
}

fn name() -> String {
    std::thread::current().name().unwrap_or_default().to_owned()
}

/// A computing task that never yields holds no worker that the other tasks need.
#[test]
fn a_cpu_task_leaves_the_workers_to_the_rest() {
    let runtime = computing();
    let handle = runtime.handle();
    assert!(handle.schedules(TaskClass::Cpu));
    assert!(!handle.schedules(TaskClass::Control));
    let (release, held) = std::sync::mpsc::channel();
    let cpu = handle.task().class(TaskClass::Cpu).spawn(async move {
        let released = held.recv_timeout(std::time::Duration::from_secs(10));
        (name(), released.is_ok())
    });
    let user = handle.spawn(async move {
        release.send(()).expect("the computing task waits");
        name()
    });
    let (user, cpu) = runtime.block_on(async { (user.await, cpu.await) });
    assert_eq!(user.expect("ran"), "turul-rt-native-0");
    assert_eq!(
        cpu.expect("ran"),
        ("turul-rt-native-compute-0".to_owned(), true)
    );
}

/// The class is the task's own, and its runtime is current in it: what it spawns runs on the other workers.
#[test]
fn what_a_cpu_task_spawns_is_an_ordinary_task() {
    let runtime = computing();
    let spawned = runtime.handle().task().class(TaskClass::Cpu).spawn(async {
        turul_rt_core::RuntimeHandle::current()
            .spawn(async { name() })
            .await
    });
    let ran = runtime.block_on(spawned).expect("ran").expect("ran");
    assert_eq!(ran, "turul-rt-native-0");
}

#[test]
fn shutdown_cancels_a_pending_cpu_task() {
    let mut runtime = computing();
    let pending = runtime
        .handle()
        .task()
        .class(TaskClass::Cpu)
        .spawn(std::future::pending::<()>());
    runtime.shutdown();
    let ended = async_io::block_on(pending).expect_err("cancelled");
    assert!(ended.is_cancelled());
}

#[test]
fn a_cpu_task_runs_with_the_rest_where_there_are_no_compute_workers() {
    let runtime = Runtime::multi_thread(1).expect("starts");
    let handle = runtime.handle();
    assert!(!handle.schedules(TaskClass::Cpu));
    let task = handle.task().class(TaskClass::Cpu).spawn(async { name() });
    assert_eq!(runtime.block_on(task).expect("ran"), "turul-rt-native-0");
}

#[test]
fn compute_workers_that_cannot_be_had_are_refused() {
    let one = Options::new().compute_workers(1);
    assert!(Runtime::current_thread_with(one).is_err());
    assert!(Runtime::multi_thread_with(Options::new().compute_workers(0), 1).is_err());
    assert!(Runtime::multi_thread_with(one.scheduler(Scheduler::Reference), 1).is_err());
}

/// What the schedulers of the other workers take is not asked of the compute workers.
#[test]
fn compute_workers_stand_beside_a_scheduler_with_settings_of_its_own() {
    let options = Options::new()
        .scheduler(Scheduler::WorkerLocalHandoff)
        .fresh_first(8)
        .admit_shared(true)
        .steal_half(true)
        .compute_workers(1);
    let runtime = Runtime::multi_thread_with(options, 1).expect("starts");
    let task = runtime
        .handle()
        .task()
        .class(TaskClass::Cpu)
        .spawn(async { name() });
    let ran = runtime.block_on(task).expect("ran");
    assert_eq!(ran, "turul-rt-native-compute-0");
}

/// A task of a class spawned on a scope is the scope's: it is cancelled with it, and one spawned after is never polled.
#[test]
fn a_scope_owns_its_cpu_tasks() {
    let runtime = computing();
    let scope = runtime.handle().scope();
    let (started, seen) = std::sync::mpsc::channel();
    let running = scope.task().class(TaskClass::Cpu).spawn(async move {
        started.send(name()).expect("the test waits");
        std::future::pending::<()>().await;
    });
    let on = seen.recv_timeout(std::time::Duration::from_secs(10));
    assert_eq!(on.expect("started"), "turul-rt-native-compute-0");
    let held = scope.handle();
    scope.cancel();
    let ended = runtime.block_on(running).expect_err("cancelled");
    assert!(ended.is_cancelled());
    let late = held
        .task()
        .class(TaskClass::Cpu)
        .spawn(async { panic!("a task of a cancelled scope was polled") });
    let ended: Result<(), _> = runtime.block_on(late);
    assert!(ended.expect_err("cancelled").is_cancelled());
}

/// While the compute worker is held, a lent worker runs what waits for it; no more than were lent.
#[test]
fn an_idle_worker_is_lent_to_waiting_computing() {
    let mut options = Options::new().compute_workers(1).compute_lending(1);
    if std::env::var("TURUL_RT_NATIVE_CANDIDATE").is_ok_and(|named| named == "reference") {
        options = options.scheduler(Scheduler::WorkerLocal);
    }
    let runtime = Runtime::multi_thread_with(options, 2).expect("starts");
    let held = |started: std::sync::mpsc::Sender<String>| {
        let (release, released) = std::sync::mpsc::channel::<()>();
        let task = runtime
            .handle()
            .task()
            .class(TaskClass::Cpu)
            .spawn(async move {
                started.send(name()).expect("the test waits");
                released.recv().expect("the test releases");
            });
        (release, task)
    };
    let (started, seen) = std::sync::mpsc::channel();
    let wait = std::time::Duration::from_secs(10);
    let (first, on_compute) = held(started.clone());
    let compute = seen.recv_timeout(wait).expect("started");
    assert_eq!(compute, "turul-rt-native-compute-0");
    let (second, on_lent) = held(started.clone());
    let lent = seen.recv_timeout(wait).expect("a worker was lent");
    assert!(!lent.contains("compute"), "ran on {lent}");
    // One worker was lent, so a third waits.
    let (third, waiting) = held(started);
    assert!(
        seen.recv_timeout(std::time::Duration::from_millis(200))
            .is_err()
    );
    for release in [first, second, third] {
        release.send(()).expect("held");
    }
    for task in [on_compute, on_lent, waiting] {
        runtime.block_on(task).expect("ran");
    }
}

/// A borrowed task cancelled while a lent worker polls it, by abort or by its scope, is destroyed on a lent worker,
/// and the place lent is given back even when that destruction panics.
#[test]
fn a_lent_place_is_given_back_after_a_cancel_and_a_destructor_that_panics() {
    let mut options = Options::new().compute_workers(1).compute_lending(1);
    if std::env::var("TURUL_RT_NATIVE_CANDIDATE").is_ok_and(|named| named == "reference") {
        options = options.scheduler(Scheduler::WorkerLocal);
    }
    let runtime = Runtime::multi_thread_with(options, 2).expect("starts");
    let wait = std::time::Duration::from_secs(10);
    // Holds the compute worker throughout, so that whatever follows runs only on a lent one.
    let (release_compute, compute_released) = std::sync::mpsc::channel::<()>();
    let (started, seen) = std::sync::mpsc::channel();
    let holding = runtime
        .handle()
        .task()
        .class(TaskClass::Cpu)
        .spawn(async move {
            started.send(name()).expect("the test waits");
            compute_released.recv().expect("the test releases");
        });
    assert_eq!(
        seen.recv_timeout(wait).expect("started"),
        "turul-rt-native-compute-0"
    );

    struct Destroyed {
        on: std::sync::mpsc::Sender<String>,
        panics: bool,
    }
    impl Drop for Destroyed {
        fn drop(&mut self) {
            let _ = self.on.send(name());
            assert!(!self.panics, "expected: a destructor that panics");
        }
    }

    for (by_scope, panics) in [(false, false), (false, true), (true, false), (true, true)] {
        let scope = runtime.handle().scope();
        let (release, released) = std::sync::mpsc::channel::<()>();
        let (started, seen) = std::sync::mpsc::channel();
        let (on, destroyed) = std::sync::mpsc::channel();
        let guard = Destroyed { on, panics };
        let running = scope.task().class(TaskClass::Cpu).spawn(async move {
            let _guard = guard;
            started.send(name()).expect("the test waits");
            released.recv().expect("the test releases");
            std::future::pending::<()>().await;
        });
        let lent = seen.recv_timeout(wait).expect("a worker was lent");
        assert!(!lent.contains("compute"), "ran on {lent}");
        if by_scope {
            scope.cancel();
        } else {
            running.abort();
        }
        release.send(()).expect("held");
        let ended = runtime.block_on(running).expect_err("cancelled");
        assert!(ended.is_cancelled(), "{ended}");
        let on = destroyed
            .try_recv()
            .expect("destroyed before it was reported");
        assert!(!on.contains("compute"), "destroyed on {on}");

        // The place is back and the worker alive: the next borrowed task runs.
        let (ran, seen) = std::sync::mpsc::channel();
        let next = runtime
            .handle()
            .task()
            .class(TaskClass::Cpu)
            .spawn(async move { ran.send(name()).expect("the test waits") });
        let next_on = seen.recv_timeout(wait).expect("the lent place was lost");
        assert!(!next_on.contains("compute"), "ran on {next_on}");
        runtime.block_on(next).expect("ran");
    }
    release_compute.send(()).expect("held");
    runtime.block_on(holding).expect("ran");
}

/// Lending needs compute workers to lend to, and leaves a worker free of computing.
#[test]
fn lending_is_refused_without_compute_workers_or_a_worker_left_free() {
    for options in [
        Options::new().compute_lending(1),
        Options::new().compute_workers(1).compute_lending(0),
        Options::new().compute_workers(1).compute_lending(2),
    ] {
        let refused = Runtime::multi_thread_with(options, 2);
        assert!(refused.is_err());
    }
}

/// A `Control` task runs on a worker of its own while every other worker is held.
#[test]
fn a_control_task_runs_while_every_other_worker_is_held() {
    let mut options = Options::new().compute_workers(1).control_workers(1);
    if std::env::var("TURUL_RT_NATIVE_CANDIDATE").is_ok_and(|named| named == "reference") {
        options = options.scheduler(Scheduler::WorkerLocal);
    }
    let runtime = Runtime::multi_thread_with(options, 1).expect("starts");
    let handle = runtime.handle();
    assert!(handle.schedules(TaskClass::Control));
    let wait = std::time::Duration::from_secs(10);
    let held: Vec<_> = [TaskClass::User, TaskClass::Cpu]
        .into_iter()
        .map(|class| {
            let (started, seen) = std::sync::mpsc::channel();
            let (release, released) = std::sync::mpsc::channel::<()>();
            let task = handle.task().class(class).spawn(async move {
                started.send(()).expect("the test waits");
                released.recv().expect("the test releases");
            });
            seen.recv_timeout(wait).expect("started");
            (release, task)
        })
        .collect();
    let (ran, seen) = std::sync::mpsc::channel();
    let control = handle
        .task()
        .class(TaskClass::Control)
        .spawn(async move { ran.send(name()).expect("the test waits") });
    assert_eq!(
        seen.recv_timeout(wait).expect("ran"),
        "turul-rt-native-control-0"
    );
    for (release, task) in held {
        release.send(()).expect("held");
        runtime.block_on(task).expect("ran");
    }
    runtime.block_on(control).expect("ran");
}

#[test]
fn control_workers_that_cannot_be_had_are_refused() {
    let one = Options::new().control_workers(1);
    assert!(Runtime::current_thread_with(one).is_err());
    assert!(Runtime::multi_thread_with(Options::new().control_workers(0), 1).is_err());
    assert!(Runtime::multi_thread_with(one.scheduler(Scheduler::Reference), 1).is_err());
}

/// What a measurement of wake-ups needs beside the executor's counts: what the drivers and the watcher did, and the
/// timers registered.
#[cfg(all(unix, feature = "counters"))]
#[test]
fn the_drivers_and_the_timers_are_counted() {
    let runtime = Runtime::settled_by(Options::new(), 2, &|_| Ok(None)).unwrap();
    let handle = runtime.handle();
    let (bound, address) = mpsc::channel();
    let read = handle.spawn(async move {
        let listener = TcpListener::bind(([127, 0, 0, 1], 0).into()).await.unwrap();
        bound.send(listener.local_addr().unwrap()).unwrap();
        let (mut stream, _) = listener.accept().await.unwrap();
        poll_fn(|cx| Pin::new(&mut stream).poll_read(cx, &mut [0; 1]))
            .await
            .unwrap()
    });
    let mut client = std::net::TcpStream::connect(address.recv_timeout(PATIENCE).unwrap()).unwrap();
    thread::sleep(Duration::from_millis(20));
    client.write_all(&[1]).unwrap();
    assert_eq!(runtime.block_on(read).unwrap(), 1);
    let handle = runtime.handle();
    runtime.block_on(handle.sleep_until(handle.now() + Duration::from_millis(2)));
    let counts: std::collections::HashMap<_, _> = runtime.counts().into_iter().collect();
    for name in [
        "reactor_looks",
        "reactor_waits",
        "reactor_empty_waits",
        "reactor_woken",
        "standby_parks",
        "standby_unparks",
        "reactor_interrupts",
        "drivers_summoned",
        "reactor_releases",
        "watcher_periods",
        "timers_registered",
    ] {
        assert!(counts.contains_key(name), "{name}: {counts:?}");
    }
    assert!(counts["reactor_waits"] > 0, "{counts:?}");
    assert!(counts["reactor_woken"] > 0, "{counts:?}");
    assert_eq!(counts["timers_registered"], 1, "{counts:?}");
    assert!(runtime.settings().contains(&("counters", "yes".to_owned())));
}

/// The blocking call runs on the worker whose private slot holds what it waits for, so the slot has to be given up.
#[test]
fn block_on_inside_a_task_runs_a_child_that_went_to_a_private_slot() {
    let options = Options::new()
        .scheduler(Scheduler::WorkerLocalHandoff)
        .next_task_slot(NextTask::Private);
    for (options, class) in [
        (options, TaskClass::User),
        (options.compute_workers(2), TaskClass::Cpu),
    ] {
        let runtime = std::sync::Arc::new(Runtime::multi_thread_with(options, 3).unwrap());
        let inner = std::sync::Arc::clone(&runtime);
        let (done, result) = std::sync::mpsc::channel();
        drop(runtime.handle().task().class(class).spawn(async move {
            let child = inner.handle().task().class(class).spawn(async { 7 });
            done.send(inner.block_on(child)).unwrap();
        }));
        let answer = result
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("the child never ran");
        assert_eq!(answer.expect("the child finished"), 7);
    }
}

/// The reference loses a task in a shutdown race, so nothing but a build that asks for it may select it.
#[cfg(not(feature = "experimental-reference-scheduler"))]
#[test]
fn a_standard_build_refuses_the_reference_scheduler() {
    for refused in [
        Runtime::multi_thread_with(Scheduler::Reference, 2),
        Runtime::current_thread_with(Scheduler::Reference),
    ] {
        let error = refused.err().expect("the reference was built");
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput);
        assert!(
            error
                .to_string()
                .contains("experimental-reference-scheduler"),
            "{error}"
        );
    }
}
