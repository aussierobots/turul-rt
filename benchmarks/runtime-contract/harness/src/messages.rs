//! What a message between two tasks costs, by the channel that carries it. Each pair is two tasks that pass a number to
//! and fro: the first sends, the second echoes.
//!
//! `msg/<series>/<link>/<placement>/<pairs>`:
//! - link `slot` is a mailbox of one place, a lock and a waker, so that what is measured is the scheduler's own part;
//!   `async-channel` is what `turul_rt_core::sync::mpsc` is built on; `tokio`, which the plain-tokio harness adds, is tokio's
//!   `mpsc`; `frames` is in place of a link for streams of frames, see [`frames`];
//! - placement `spread` leaves each task where the runtime puts it; `together` puts the two of a pair on one worker, for
//!   a runtime whose tasks belong to workers, which the others take no notice of; `beside<N>` is `spread` while `N`
//!   other tasks each hold a worker.
//!
//! Each sample emits the nanoseconds a message and, where the runtime counts them, what its scheduler did for each
//! message. The last row is the number of messages of the whole process, so that its processor time can be shared out.

use std::future::{Future, poll_fn};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Poll, Waker};
use std::thread;
use std::time::{Duration, Instant};

use crate::sites::Rt;

/// Messages each way for one pair in one sample: enough that spawning the pair is a small part of it.
const EXCHANGES: u64 = 1_000;
const WARM_UP: usize = 3;

#[derive(Clone, Copy)]
enum Placement {
    Spread,
    Together,
    /// Placed as `Spread`, while this many other tasks each hold a worker and never yield.
    Beside(usize),
}

#[derive(Clone, Copy)]
pub struct Spec {
    placement: Placement,
    pairs: usize,
}

/// Reads `<link>/<placement>/<pairs>`: the name of the link, for the harness to pick, and the rest.
pub fn parse(spec: &str) -> Option<(&str, Spec)> {
    let mut parts = spec.split('/');
    let link = parts.next()?;
    let placement = match parts.next()? {
        "spread" => Placement::Spread,
        "together" => Placement::Together,
        other => Placement::Beside(other.strip_prefix("beside")?.parse().ok()?),
    };
    let pairs = parts.next()?.parse().ok()?;
    parts
        .next()
        .is_none()
        .then_some((link, Spec { placement, pairs }))
}

/// Runs what `spawn` spawns on worker `worker`, on a runtime that can say where a task goes.
pub type Place = fn(usize, &mut dyn FnMut());

/// One value and whoever waits for it.
#[derive(Default)]
pub struct Mailbox(Mutex<(Option<u64>, Option<Waker>)>);

impl Mailbox {
    fn send(&self, value: u64) {
        let waker = {
            let mut state = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            state.0 = Some(value);
            state.1.take()
        };
        if let Some(waker) = waker {
            waker.wake();
        }
    }

    async fn receive(&self) -> u64 {
        poll_fn(|cx| {
            let mut state = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            match state.0.take() {
                Some(value) => Poll::Ready(value),
                None => {
                    state.1 = Some(cx.waker().clone());
                    Poll::Pending
                }
            }
        })
        .await
    }
}

pub trait Send1: Send + 'static {
    fn send(&self, value: u64) -> impl Future<Output = ()> + Send;
}

pub trait Receive1: Send + 'static {
    fn receive(&mut self) -> impl Future<Output = u64> + Send;
}

/// One direction between two tasks, holding one value.
pub trait Link {
    type Sender: Send1;
    type Receiver: Receive1;
    fn open() -> (Self::Sender, Self::Receiver);
}

pub struct Slot;

impl Link for Slot {
    type Sender = Arc<Mailbox>;
    type Receiver = Arc<Mailbox>;

    fn open() -> (Self::Sender, Self::Receiver) {
        let mailbox = Arc::new(Mailbox::default());
        (Arc::clone(&mailbox), mailbox)
    }
}

impl Send1 for Arc<Mailbox> {
    async fn send(&self, value: u64) {
        Mailbox::send(self, value);
    }
}

impl Receive1 for Arc<Mailbox> {
    async fn receive(&mut self) -> u64 {
        Mailbox::receive(self).await
    }
}

pub struct AsyncChannel;

impl Link for AsyncChannel {
    type Sender = async_channel::Sender<u64>;
    type Receiver = async_channel::Receiver<u64>;

    fn open() -> (Self::Sender, Self::Receiver) {
        async_channel::bounded(1)
    }
}

impl Send1 for async_channel::Sender<u64> {
    async fn send(&self, value: u64) {
        async_channel::Sender::send(self, value)
            .await
            .expect("the partner is there");
    }
}

impl Receive1 for async_channel::Receiver<u64> {
    async fn receive(&mut self) -> u64 {
        self.recv().await.expect("a message")
    }
}

/// Counts the times the task asking is found on another thread than the last time.
struct Moves {
    last: thread::ThreadId,
    count: u64,
}

impl Moves {
    fn new() -> Self {
        Self {
            last: thread::current().id(),
            count: 0,
        }
    }

    fn look(&mut self) {
        let now = thread::current().id();
        self.count += u64::from(now != self.last);
        self.last = now;
    }
}

/// Spawns every pair, waits for them all and returns how often their tasks moved.
async fn sample<R: Rt, L: Link>(rt: &R, spec: Spec, place: Place) -> u64 {
    let moves = Arc::new(AtomicU64::new(0));
    let mut tasks = Vec::with_capacity(spec.pairs * 2);
    for pair in 0..spec.pairs {
        let (to_echo, mut from_caller) = L::open();
        let (to_caller, mut from_echo) = L::open();
        let moved = Arc::clone(&moves);
        let caller = async move {
            let mut moves = Moves::new();
            for round in 0..EXCHANGES {
                to_echo.send(round).await;
                assert_eq!(from_echo.receive().await, round);
                moves.look();
            }
            moved.fetch_add(moves.count, Ordering::Relaxed);
        };
        let moved = Arc::clone(&moves);
        let echo = async move {
            let mut moves = Moves::new();
            for _ in 0..EXCHANGES {
                let value = from_caller.receive().await;
                moves.look();
                to_caller.send(value).await;
            }
            moved.fetch_add(moves.count, Ordering::Relaxed);
        };
        let (mut caller, mut echo) = (Some(caller), Some(echo));
        let mut spawn = || {
            tasks.push(rt.spawn(echo.take().expect("spawned once")));
            tasks.push(rt.spawn(caller.take().expect("spawned once")));
        };
        match spec.placement {
            Placement::Spread | Placement::Beside(_) => spawn(),
            Placement::Together => place(pair, &mut spawn),
        }
    }
    for task in tasks {
        task.await;
    }
    moves.load(Ordering::Relaxed)
}

/// Samples for `MSG_SECONDS` seconds (half a second when not set) after a warm-up. `wake_ups` reads the runtime's count.
pub async fn run<R: Rt, L: Link>(
    rt: R,
    spec: Spec,
    place: Place,
    // What the scheduler has counted so far, by name; empty where it counts nothing.
    counted: impl Fn() -> Vec<(&'static str, u64)>,
    emit: fn(&str, f64),
) {
    let seconds = std::env::var("MSG_SECONDS")
        .ok()
        .and_then(|seconds| seconds.parse().ok())
        .unwrap_or(0.5);
    let in_a_sample = 2 * EXCHANGES * spec.pairs as u64;
    let held = hold(&rt, spec);
    let mut samples = 0;
    let mut began = Instant::now();
    loop {
        let before = counted();
        let started = Instant::now();
        let moves = sample::<R, L>(&rt, spec, place).await;
        let elapsed = started.elapsed();
        samples += 1;
        if samples <= WARM_UP {
            began = Instant::now();
            continue;
        }
        let messages = in_a_sample as f64;
        emit("ns_per_message", elapsed.as_secs_f64() * 1e9 / messages);
        emit("moves_per_message", moves as f64 / messages);
        per_message(before, counted(), messages, emit);
        if began.elapsed() >= Duration::from_secs_f64(seconds) {
            break;
        }
    }
    emit("messages", (samples as u64 * in_a_sample) as f64);
    held.release().await;
}

/// Tasks that each hold a worker in one poll until released.
struct Held<R: Rt> {
    release: Arc<AtomicBool>,
    tasks: Vec<R::Join<()>>,
}

impl<R: Rt> Held<R> {
    async fn release(self) {
        self.release.store(true, Ordering::Relaxed);
        for task in self.tasks {
            task.await;
        }
    }
}

/// Starts the tasks the placement asks for and returns once each is running.
fn hold<R: Rt>(rt: &R, spec: Spec) -> Held<R> {
    let count = match spec.placement {
        Placement::Beside(count) => count,
        Placement::Spread | Placement::Together => 0,
    };
    let release = Arc::new(AtomicBool::new(false));
    let running = Arc::new(AtomicUsize::new(0));
    let tasks = (0..count)
        .map(|_| {
            let (release, running) = (Arc::clone(&release), Arc::clone(&running));
            rt.spawn(async move {
                running.fetch_add(1, Ordering::Relaxed);
                while !release.load(Ordering::Relaxed) {
                    std::hint::spin_loop();
                }
            })
        })
        .collect();
    let began = Instant::now();
    while running.load(Ordering::Relaxed) < count {
        assert!(
            began.elapsed() < Duration::from_secs(5),
            "beside<N> needs more than N workers"
        );
        std::thread::yield_now();
    }
    Held { release, tasks }
}

/// Frames in one response of the `frames` workload.
const FRAMES: u64 = 16;
/// Responses each stream makes in a sample.
const RESPONSES: u64 = 200;

/// Reports what the scheduler counted between two readings, for each of `messages`.
fn per_message(
    before: Vec<(&'static str, u64)>,
    after: Vec<(&'static str, u64)>,
    messages: f64,
    emit: fn(&str, f64),
) {
    for ((name, before), (_, after)) in before.into_iter().zip(after) {
        emit(
            &format!("{name}_per_message"),
            (after - before) as f64 / messages,
        );
    }
}

/// Returns `Pending` once, having asked to be polled again.
async fn yield_once() {
    let mut yielded = false;
    poll_fn(|cx| {
        if std::mem::replace(&mut yielded, true) {
            return Poll::Ready(());
        }
        cx.waker().wake_by_ref();
        Poll::Pending
    })
    .await;
}

/// One stream: for each response a producer task, which yields before each frame, and this task, which takes every
/// frame there is each time it wakes, as a connection does before it writes. Returns how many times it took frames.
async fn stream<R: Rt>(rt: R) -> u64 {
    let mut takes = 0;
    for _ in 0..RESPONSES {
        let (sender, frames) = async_channel::bounded::<u64>(FRAMES as usize);
        let producer = rt.spawn(async move {
            for frame in 0..FRAMES {
                yield_once().await;
                sender.send(frame).await.expect("the stream is read");
            }
        });
        while frames.recv().await.is_ok() {
            while frames.try_recv().is_ok() {}
            takes += 1;
        }
        producer.await;
    }
    takes
}

/// `frames/<placement>/<streams>`: how many frames a consumer finds each time it wakes, and what a frame costs.
pub async fn frames<R: Rt>(
    rt: R,
    spec: Spec,
    counted: impl Fn() -> Vec<(&'static str, u64)>,
    emit: fn(&str, f64),
) {
    let seconds = std::env::var("MSG_SECONDS")
        .ok()
        .and_then(|seconds| seconds.parse().ok())
        .unwrap_or(0.5);
    let held = hold(&rt, spec);
    let sent = spec.pairs as u64 * RESPONSES * FRAMES;
    let mut samples = 0;
    let mut began = Instant::now();
    loop {
        let before = counted();
        let started = Instant::now();
        let streams: Vec<_> = (0..spec.pairs)
            .map(|_| rt.spawn(stream(rt.clone())))
            .collect();
        let mut takes = 0;
        for stream in streams {
            takes += stream.await;
        }
        let elapsed = started.elapsed();
        samples += 1;
        if samples <= WARM_UP {
            began = Instant::now();
            continue;
        }
        emit("ns_per_message", elapsed.as_secs_f64() * 1e9 / sent as f64);
        emit("frames_per_take", sent as f64 / takes as f64);
        per_message(before, counted(), sent as f64, emit);
        if began.elapsed() >= Duration::from_secs_f64(seconds) {
            break;
        }
    }
    emit("messages", (samples as u64 * sent) as f64);
    held.release().await;
}
