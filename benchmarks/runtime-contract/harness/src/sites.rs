//! Spawn-and-join workloads written once over a small runtime trait, so plain tokio, the turul-rt-core backends and
//! `async-executor` used directly all run exactly the same code. Included by both harnesses.
//!
//! A workload is a site (who spawns), a completion (whether tasks may finish while others are still being spawned) and
//! a shape (what a task does). `Spec::parse` reads `<site>/<completion>/<shape>`:
//!
//! - sites: `outside` (a thread outside the runtime, through `block_on`), `inside` (one task on a worker, as a request
//!   handler spawns) and `producers2` or `producers4` (that many tasks spawning at once);
//! - completions: `immediate` (joined in order), `gated` (every task waits until all are spawned, so submission is
//!   timed without completions contending with it, and the run from the gate opening to the last join is timed apart),
//!   `detached` (the handles are dropped and a counter says when all have finished: no result is read) and `unordered`
//!   (the handles are dropped and each task sends its index down a channel, read as they arrive);
//! - shapes: `trivial`, `cpu` (about 5 microseconds of computing), `yields` (four yields), `nested` (spawns and joins two
//!   children), `nested_inline` (the same two children polled inside the task, spawning nothing) and `pingpong` (tasks in
//!   pairs trading eight messages over channels, which wakes across workers).
//!
//! Every task returns its index and every join is checked.

use std::future::{Future, poll_fn};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Context, Poll, Waker};
use std::time::Instant;

/// How many tasks one round spawns, 1,000 unless `SPAWN_TASKS` names another number. A site with several producers divides
/// them among the producers, so four producers spawn 250 each by default.
pub fn tasks() -> usize {
    static TASKS: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *TASKS.get_or_init(|| {
        std::env::var("SPAWN_TASKS")
            .ok()
            .and_then(|tasks| tasks.parse().ok())
            .unwrap_or(1000)
    })
}
const CPU_ROUNDS: u64 = 5_000;
const EXCHANGES: usize = 8;

/// What a harness provides: spawn a task, get a future of its output.
pub trait Rt: Clone + Send + Sync + 'static {
    type Join<T: Send + 'static>: Future<Output = T> + Send + 'static;

    fn spawn<T: Send + 'static>(
        &self,
        future: impl Future<Output = T> + Send + 'static,
    ) -> Self::Join<T>;

    /// Lets the task run on with nobody reading its result.
    fn detach<T: Send + 'static>(join: Self::Join<T>) {
        drop(join);
    }

    /// How many tasks one `spawn_batch` call takes; 1 means the runtime has no batch form.
    fn batch_size(&self) -> usize {
        1
    }

    fn spawn_batch<T: Send + 'static, F: Future<Output = T> + Send + 'static>(
        &self,
        futures: Vec<F>,
    ) -> Vec<Self::Join<T>> {
        futures
            .into_iter()
            .map(|future| self.spawn(future))
            .collect()
    }
}

/// Turns a join handle that reports an error into a future of the output, for the runtimes whose handles do.
pub struct Joined<H>(pub H);

impl<T, E: std::fmt::Debug, H: Future<Output = Result<T, E>> + Unpin> Future for Joined<H> {
    type Output = T;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<T> {
        Pin::new(&mut self.0)
            .poll(cx)
            .map(|result| result.expect("a task ran"))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Site {
    Outside,
    Inside,
    Producers(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    Trivial,
    Cpu,
    Yields,
    Nested,
    NestedInline,
    PingPong,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Completion {
    Immediate,
    Gated,
    Detached,
    Unordered,
}

#[derive(Clone, Copy, Debug)]
pub struct Spec {
    pub site: Site,
    pub completion: Completion,
    pub shape: Shape,
}

impl Spec {
    pub fn parse(spec: &str) -> Option<Self> {
        let mut parts = spec.split('/');
        let site = match parts.next()? {
            "outside" => Site::Outside,
            "inside" => Site::Inside,
            other => Site::Producers(other.strip_prefix("producers")?.parse().ok()?),
        };
        let completion = match parts.next()? {
            "immediate" => Completion::Immediate,
            "gated" => Completion::Gated,
            "detached" => Completion::Detached,
            "unordered" => Completion::Unordered,
            _ => return None,
        };
        let shape = match parts.next()? {
            "trivial" => Shape::Trivial,
            "cpu" => Shape::Cpu,
            "yields" => Shape::Yields,
            "nested" => Shape::Nested,
            "nested_inline" => Shape::NestedInline,
            "pingpong" => Shape::PingPong,
            _ => return None,
        };
        parts.next().is_none().then_some(Self {
            site,
            completion,
            shape,
        })
    }
}

/// Holds tasks until it is opened.
struct Gate {
    open: AtomicBool,
    wakers: Mutex<Vec<Waker>>,
}

impl Gate {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            open: AtomicBool::new(false),
            wakers: Mutex::new(Vec::new()),
        })
    }

    fn open(&self) {
        self.open.store(true, Ordering::Release);
        let wakers =
            std::mem::take(&mut *self.wakers.lock().unwrap_or_else(PoisonError::into_inner));
        for waker in wakers {
            waker.wake();
        }
    }

    async fn wait(self: Arc<Self>) {
        poll_fn(move |cx| {
            if self.open.load(Ordering::Acquire) {
                return Poll::Ready(());
            }
            let mut wakers = self.wakers.lock().unwrap_or_else(PoisonError::into_inner);
            if self.open.load(Ordering::Acquire) {
                return Poll::Ready(());
            }
            wakers.push(cx.waker().clone());
            Poll::Pending
        })
        .await;
    }
}

/// Counts tasks down to zero and wakes whoever waits for that.
struct Latch {
    remaining: AtomicUsize,
    waker: Mutex<Option<Waker>>,
}

impl Latch {
    fn new(count: usize) -> Arc<Self> {
        Arc::new(Self {
            remaining: AtomicUsize::new(count),
            waker: Mutex::new(None),
        })
    }

    fn arrive(&self) {
        if self.remaining.fetch_sub(1, Ordering::AcqRel) == 1
            && let Some(waker) = self
                .waker
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .take()
        {
            waker.wake();
        }
    }

    async fn wait(&self) {
        poll_fn(|cx| {
            if self.remaining.load(Ordering::Acquire) == 0 {
                return Poll::Ready(());
            }
            *self.waker.lock().unwrap_or_else(PoisonError::into_inner) = Some(cx.waker().clone());
            if self.remaining.load(Ordering::Acquire) == 0 {
                Poll::Ready(())
            } else {
                Poll::Pending
            }
        })
        .await;
    }
}

/// How a task reports that it finished, when nobody joins it.
#[derive(Clone)]
enum Sink {
    None,
    Latch(Arc<Latch>),
    Channel(async_channel::Sender<usize>),
}

impl Sink {
    async fn done(&self, index: usize) {
        match self {
            Self::None => {}
            Self::Latch(latch) => latch.arrive(),
            Self::Channel(sender) => sender.send(index).await.expect("the collector is there"),
        }
    }
}

async fn join2(first: impl Future<Output = usize>, second: impl Future<Output = usize>) -> usize {
    let (mut first, mut second) = (std::pin::pin!(first), std::pin::pin!(second));
    let (mut a, mut b) = (None, None);
    poll_fn(|cx| {
        if a.is_none()
            && let Poll::Ready(value) = first.as_mut().poll(cx)
        {
            a = Some(value);
        }
        if b.is_none()
            && let Poll::Ready(value) = second.as_mut().poll(cx)
        {
            b = Some(value);
        }
        match (a, b) {
            (Some(a), Some(b)) => Poll::Ready(a + b),
            _ => Poll::Pending,
        }
    })
    .await
}

pub async fn yield_now() {
    let mut yielded = false;
    poll_fn(move |cx| {
        if yielded {
            return Poll::Ready(());
        }
        yielded = true;
        cx.waker().wake_by_ref();
        Poll::Pending
    })
    .await;
}

/// A fixed amount of computing whose result the compiler cannot discard.
fn work(seed: u64, rounds: u64) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325 ^ seed;
    for index in 0..rounds {
        hash ^= index & 0xff;
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    std::hint::black_box(hash)
}

async fn body<R: Rt>(
    rt: Option<R>,
    shape: Shape,
    index: usize,
    gate: Option<Arc<Gate>>,
    sink: Sink,
) -> usize {
    if let Some(gate) = gate {
        gate.wait().await;
    }
    match shape {
        Shape::Trivial | Shape::PingPong => {}
        Shape::Cpu => {
            work(index as u64, CPU_ROUNDS);
        }
        Shape::Yields => {
            for _ in 0..4 {
                yield_now().await;
            }
        }
        Shape::Nested => {
            let rt = rt.expect("a nested task has its runtime");
            let (first, second) = (rt.spawn(async { 1usize }), rt.spawn(async { 2usize }));
            assert_eq!(first.await + second.await, 3);
        }
        Shape::NestedInline => {
            assert_eq!(join2(async { 1usize }, async { 2usize }).await, 3);
        }
    }
    sink.done(index).await;
    index
}

/// One half of a pair: sends and receives `EXCHANGES` times over channels of one place, the first half sending first.
async fn pingpong(
    index: usize,
    first: bool,
    send: async_channel::Sender<usize>,
    receive: async_channel::Receiver<usize>,
    gate: Option<Arc<Gate>>,
    sink: Sink,
) -> usize {
    if let Some(gate) = gate {
        gate.wait().await;
    }
    for round in 0..EXCHANGES {
        if first {
            send.send(round).await.expect("the partner is there");
            assert_eq!(receive.recv().await.expect("a reply"), round);
        } else {
            let got = receive.recv().await.expect("a message");
            send.send(got).await.expect("the partner is there");
        }
    }
    sink.done(index).await;
    index
}

struct Phases {
    spawn_ns: f64,
    rest_ns: f64,
}

/// Spawns `tasks` tasks of `spec.shape`, opens the gate if there is one, and joins them all.
async fn round<R: Rt>(rt: &R, spec: Spec, tasks: usize) -> Phases {
    let gate = (spec.completion == Completion::Gated).then(Gate::new);
    let (sink, collector) = match spec.completion {
        Completion::Detached => (Sink::Latch(Latch::new(tasks)), None),
        Completion::Unordered => {
            let (sender, receiver) = async_channel::unbounded();
            (Sink::Channel(sender), Some(receiver))
        }
        _ => (Sink::None, None),
    };
    let began = Instant::now();
    let nested = (spec.shape == Shape::Nested).then(|| rt.clone());
    let joins: Vec<R::Join<usize>> = if spec.shape == Shape::PingPong {
        let mut joins = Vec::with_capacity(tasks);
        for pair in 0..tasks / 2 {
            let (to_second, from_first) = async_channel::bounded(1);
            let (to_first, from_second) = async_channel::bounded(1);
            joins.push(rt.spawn(pingpong(
                2 * pair,
                true,
                to_second,
                from_second,
                gate.clone(),
                sink.clone(),
            )));
            joins.push(rt.spawn(pingpong(
                2 * pair + 1,
                false,
                to_first,
                from_first,
                gate.clone(),
                sink.clone(),
            )));
        }
        joins
    } else if rt.batch_size() > 1 {
        let mut joins = Vec::with_capacity(tasks);
        for chunk in (0..tasks).collect::<Vec<_>>().chunks(rt.batch_size()) {
            let futures = chunk
                .iter()
                .map(|&index| {
                    body(
                        nested.clone(),
                        spec.shape,
                        index,
                        gate.clone(),
                        sink.clone(),
                    )
                })
                .collect();
            joins.extend(rt.spawn_batch(futures));
        }
        joins
    } else {
        (0..tasks)
            .map(|index| {
                rt.spawn(body(
                    nested.clone(),
                    spec.shape,
                    index,
                    gate.clone(),
                    sink.clone(),
                ))
            })
            .collect()
    };
    let spawned = Instant::now();
    if let Some(gate) = &gate {
        gate.open();
    }
    match spec.completion {
        Completion::Immediate | Completion::Gated => {
            for (index, join) in joins.into_iter().enumerate() {
                assert_eq!(join.await, index);
            }
        }
        Completion::Detached => {
            joins.into_iter().for_each(R::detach);
            let Sink::Latch(latch) = &sink else {
                unreachable!("a detached round has a latch")
            };
            latch.wait().await;
        }
        Completion::Unordered => {
            joins.into_iter().for_each(R::detach);
            let collector = collector.expect("an unordered round has a collector");
            let mut sum = 0usize;
            for _ in 0..tasks {
                sum += collector.recv().await.expect("a result");
            }
            assert_eq!(sum, tasks * (tasks - 1) / 2);
        }
    }
    let done = Instant::now();
    Phases {
        spawn_ns: (spawned - began).as_secs_f64() * 1e9 / tasks as f64,
        rest_ns: (done - spawned).as_secs_f64() * 1e9 / tasks as f64,
    }
}

/// Whether the measured rounds run for a fixed count or for `SPAWN_SECONDS` seconds, which a profiler needs.
fn keep_going(round: usize, began: Instant) -> bool {
    match std::env::var("SPAWN_SECONDS")
        .ok()
        .and_then(|seconds| seconds.parse::<f64>().ok())
    {
        Some(seconds) => began.elapsed().as_secs_f64() < seconds,
        None => round < 200,
    }
}

async fn series<R: Rt>(rt: R, spec: Spec, emit: fn(&str, f64)) {
    let producers = match spec.site {
        Site::Producers(count) => count,
        _ => 1,
    };
    let tasks = tasks();
    let share = tasks / producers;
    let batch = |rt: R| async move {
        if producers == 1 {
            return round(&rt, spec, tasks).await;
        }
        let tasks: Vec<_> = (0..producers)
            .map(|_| {
                let inner = rt.clone();
                rt.spawn(async move {
                    round(&inner, spec, share).await;
                })
            })
            .collect();
        let began = Instant::now();
        for task in tasks {
            task.await;
        }
        Phases {
            spawn_ns: 0.0,
            rest_ns: began.elapsed().as_secs_f64() * 1e9 / (share * producers) as f64,
        }
    };
    for _ in 0..20 {
        batch(rt.clone()).await;
    }
    let began = Instant::now();
    let mut index = 0;
    while keep_going(index, began) {
        let started = Instant::now();
        let phases = batch(rt.clone()).await;
        emit(
            "ns_per_task",
            started.elapsed().as_secs_f64() * 1e9 / (share * producers) as f64,
        );
        if producers == 1 {
            emit("spawn_ns_per_task", phases.spawn_ns);
            let unit = match spec.completion {
                Completion::Immediate => "join_ns_per_task",
                Completion::Gated => "open_to_done_ns_per_task",
                Completion::Detached => "latch_ns_per_task",
                Completion::Unordered => "collect_ns_per_task",
            };
            emit(unit, phases.rest_ns);
        }
        index += 1;
    }
}

/// Runs `spec` on `rt` from the thread that is inside `block_on`, printing each sample through `emit(unit, value)`.
pub async fn run<R: Rt>(rt: R, spec: Spec, emit: fn(&str, f64)) {
    match spec.site {
        Site::Inside => {
            let inner = rt.clone();
            rt.spawn(series(inner, spec, emit)).await;
        }
        _ => series(rt, spec, emit).await,
    }
}
