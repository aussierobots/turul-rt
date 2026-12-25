//! The scheduler study through the turul-rt-core contract and, on the native build, through `async-executor` used directly.
//! `sched/<series>/<site>/<completion>/<shape>` names a workload (see `sites`); the series is `turul` (the backend this
//! build measures) or, on the native build, `executor`, `static`, `roundrobin` or `many<N>`:
//!
//! - `executor`: `async-executor`'s ordinary executor, where every spawn and every completion takes one registry lock;
//! - `static`: its static executor, which has no registry and no shared reference count;
//! - `roundrobin`: one ordinary executor for each worker thread, each spawn going to the next in turn;
//! - `many<N>`: the ordinary executor, spawning through `spawn_many` in batches of N;
//! - `tracked[-choice][-leaked][-s<shards>]`: the static executor with a registry of task wakers kept by the harness in
//!   mutexes, which prices a registry that does not serialise every spawn and completion on one lock (it records tasks;
//!   it does not implement shutdown). The choice is where a task's entry goes: `spawner` (the default: the spawning
//!   worker's shard), `rotating` (the next shard in turn, from a counter each thread keeps), `hashed` (a hash of the
//!   task's address at its first poll), `counter` (the next in turn from one shared counter), `poller` (the worker that
//!   first polls it) or `one` (a single shard). `leaked` holds the registry by a leaked reference where the default
//!   holds it by a reference count. The default is 16 shards. Each run reports how the entries spread and how often an
//!   acquisition found the lock held;
//! - `static-counted`: the static executor and two clones of one shared reference count for each task, nothing else;
//! - `static-locked`: the static executor given the ordinary executor's structure and none of its bookkeeping: one lock
//!   held across the spawn, taken again when the task ends, and the same two clones;
//! - `reclaimable`: the executor of `turul-rt-executor`, whose registry has a shard for each worker and which shuts down
//!   and frees what it holds;
//! - `owned`: one ordinary executor for each worker thread; a task spawned from a worker goes to that worker's executor,
//!   one spawned from outside goes to the next in turn.

use std::future::Future;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use crate::load::{self, WARM_UP};
use crate::messages;
use crate::rpc;
use crate::serve;
use crate::sites::{self, Joined, Rt, Spec};
use crate::skew::{self, Policy};
use futures_io::{AsyncRead, AsyncWrite};
use std::future::poll_fn;
use std::pin::{Pin, pin};
use std::task::Poll;
#[cfg(feature = "native")]
use turul_rt_native::net::{TcpListener, TcpStream};
#[cfg(not(feature = "native"))]
use turul_rt_tokio::net::{TcpListener, TcpStream};

const READ_LIMIT: Duration = Duration::from_secs(30);

static LABEL: OnceLock<(String, String)> = OnceLock::new();

fn emit(unit: &str, value: f64) {
    let (workload, flavour) = LABEL.get().expect("the label is set before a run");
    println!("{workload}\t{flavour}\t{unit}\t{value}");
}

#[derive(Clone)]
struct Turul(turul_rt_core::RuntimeHandle);

impl Rt for Turul {
    type Join<T: Send + 'static> = Joined<turul_rt_core::JoinHandle<T>>;

    fn spawn<T: Send + 'static>(
        &self,
        future: impl Future<Output = T> + Send + 'static,
    ) -> Self::Join<T> {
        Joined(self.0.spawn(future))
    }
}

impl rpc::Cancel for Turul {
    type Task = turul_rt_core::JoinHandle<usize>;

    fn start(&self, future: impl Future<Output = usize> + Send + 'static) -> Self::Task {
        self.0.spawn(future)
    }

    async fn cancel(tasks: Vec<Self::Task>) {
        for task in &tasks {
            task.abort();
        }
        for task in tasks {
            assert!(task.await.is_err(), "a waiting task was cancelled");
        }
    }
}

/// Runs `rpc/<workload>` (the part after `rpc/`) on this build's backend. Returns false if the name is not understood.
pub fn rpc(workload: &str, flavour: &str, workers: usize, blocks: Option<fn() -> u64>) -> bool {
    LABEL
        .set((format!("rpc/{workload}"), flavour.to_owned()))
        .expect("one run a process");
    let runtime = crate::runtime(flavour, workers);
    let handle = runtime.handle();
    if let Some(load) = workload.strip_prefix("mixed/") {
        let Ok(load) = load.parse::<f64>() else {
            return false;
        };
        skew::run(
            Policy::Shared,
            load,
            Some(Turul(handle)),
            Vec::new(),
            workers,
            emit,
            rpc::mixed(),
        );
        return true;
    }
    runtime.block_on(rpc::run(Turul(handle), workload, blocks, emit))
}

/// Runs `msg/<series>/<link>/<placement>/<pairs>` (the part after `msg/`) on this build's backend. Returns false if the
/// name is not understood.
pub fn messages(workload: &str, flavour: &str, workers: usize) -> bool {
    let Some(("turul", rest)) = workload.split_once('/') else {
        return false;
    };
    let Some((link, spec)) = messages::parse(rest) else {
        return false;
    };
    LABEL
        .set((format!("msg/{workload}"), flavour.to_owned()))
        .expect("one run a process");
    let runtime = crate::runtime(flavour, workers);
    let turul = Turul(runtime.handle());
    #[cfg(feature = "native")]
    let place: messages::Place = |worker, spawn| turul_rt_executor::placed_on(worker, spawn);
    #[cfg(not(feature = "native"))]
    let place: messages::Place = |_, spawn| spawn();
    #[cfg(feature = "counters")]
    let counted = || runtime.counts();
    #[cfg(all(feature = "native", not(feature = "counters")))]
    let counted = || {
        let woken = runtime.wake_ups().map(|woken| ("wake_ups", woken as u64));
        woken.into_iter().collect::<Vec<_>>()
    };
    #[cfg(not(feature = "native"))]
    let counted = Vec::new;
    match link {
        "frames" => runtime.block_on(messages::frames(turul, spec, counted, emit)),
        "slot" => runtime.block_on(messages::run::<_, messages::Slot>(
            turul, spec, place, counted, emit,
        )),
        "async-channel" => runtime.block_on(messages::run::<_, messages::AsyncChannel>(
            turul, spec, place, counted, emit,
        )),
        _ => return false,
    }
    true
}

impl serve::Stream for TcpStream {
    async fn read_frame(&mut self, frame: &mut [u8; serve::FRAME]) -> bool {
        let mut read = 0;
        while read < frame.len() {
            match poll_fn(|cx| Pin::new(&mut *self).poll_read(cx, &mut frame[read..])).await {
                Ok(0) | Err(_) => return false,
                Ok(more) => read += more,
            }
        }
        true
    }

    async fn write_frame(&mut self, frame: &[u8; serve::FRAME]) -> bool {
        let mut written = 0;
        while written < frame.len() {
            match poll_fn(|cx| Pin::new(&mut *self).poll_write(cx, &frame[written..])).await {
                Ok(0) | Err(_) => return false,
                Ok(more) => written += more,
            }
        }
        true
    }
}

/// `echo` on `async-io`'s sockets themselves, so that what the contract's sockets cost or save can be told apart.
#[cfg(feature = "native")]
fn echo_direct(flavour: &str, workers: usize) -> bool {
    use async_io::Async;
    let runtime = crate::runtime(flavour, workers);
    let handle = runtime.handle();
    runtime.block_on(async {
        let address = std::net::SocketAddr::from(([127, 0, 0, 1], 0));
        let listener = Async::<std::net::TcpListener>::bind(address).expect("binds");
        let port = listener.get_ref().local_addr().expect("an address").port();
        serve::announce(port, Vec::new);
        loop {
            let (stream, _) = listener.accept().await.expect("accepts");
            stream.get_ref().set_nodelay(true).expect("nodelay");
            drop(handle.spawn(serve::echo(stream)));
        }
    })
}

#[cfg(feature = "native")]
impl serve::Stream for async_io::Async<std::net::TcpStream> {
    async fn read_frame(&mut self, frame: &mut [u8; serve::FRAME]) -> bool {
        let mut read = 0;
        while read < frame.len() {
            match poll_fn(|cx| Pin::new(&mut *self).poll_read(cx, &mut frame[read..])).await {
                Ok(0) | Err(_) => return false,
                Ok(more) => read += more,
            }
        }
        true
    }

    async fn write_frame(&mut self, frame: &[u8; serve::FRAME]) -> bool {
        let mut written = 0;
        while written < frame.len() {
            match poll_fn(|cx| Pin::new(&mut *self).poll_write(cx, &frame[written..])).await {
                Ok(0) | Err(_) => return false,
                Ok(more) => written += more,
            }
        }
        true
    }
}

/// `echo`, with a timer armed while each frame is waited for that never fires, as a server with a read timeout has.
async fn echo_timed(handle: turul_rt_core::RuntimeHandle, mut stream: TcpStream) {
    let mut frame = [0; serve::FRAME];
    loop {
        let read = {
            let mut limit = pin!(handle.sleep_until(handle.now() + READ_LIMIT));
            let mut read = pin!(serve::Stream::read_frame(&mut stream, &mut frame));
            poll_fn(|cx| match read.as_mut().poll(cx) {
                Poll::Ready(read) => Poll::Ready(read),
                Poll::Pending => limit.as_mut().poll(cx).map(|()| false),
            })
            .await
        };
        if !read || !serve::Stream::write_frame(&mut stream, &frame).await {
            break;
        }
    }
}

/// Runs `closed/<port>/<connections>/<seconds>`: each connection sends a frame, waits for it to come back and sends
/// the next, so the server is kept saturated. Returns false if the name is not understood.
pub fn closed(spec: &str, flavour: &str, workers: usize) -> bool {
    // Microseconds of computing each request asks the server for.
    let work: u32 = std::env::var("FRAME_WORK_US")
        .map_or(0, |value| value.parse().expect("FRAME_WORK_US is a number"));
    let parts: Vec<u64> = spec
        .split('/')
        .filter_map(|part| part.parse().ok())
        .collect();
    let [port, connections, seconds] = parts[..] else {
        return false;
    };
    let port = u16::try_from(port).expect("a port");
    let runtime = crate::runtime(flavour, workers);
    let handle = runtime.handle();
    let latencies = runtime.block_on(async {
        let began = Instant::now() + WARM_UP;
        let ends = began + Duration::from_secs(seconds);
        let mut streams = Vec::new();
        for _ in 0..connections {
            let stream = TcpStream::connect("127.0.0.1", port).await;
            streams.push(stream.expect("the server accepts"));
        }
        let clients: Vec<_> = streams
            .into_iter()
            .map(|mut stream| {
                handle.spawn(async move {
                    let mut frame = [0; serve::FRAME];
                    frame[..4].copy_from_slice(&work.to_le_bytes());
                    let (mut sent_in_all, mut taken) = (0_u64, Vec::new());
                    loop {
                        let sent = Instant::now();
                        if sent >= ends {
                            return (sent_in_all, taken);
                        }
                        assert!(serve::Stream::write_frame(&mut stream, &frame).await);
                        assert!(serve::Stream::read_frame(&mut stream, &mut frame).await);
                        sent_in_all += 1;
                        if sent >= began {
                            taken.push(sent.elapsed().as_nanos() as u64);
                        }
                    }
                })
            })
            .collect();
        let (mut sent, mut all) = (0, Vec::new());
        for client in clients {
            let (more, taken) = client.await.expect("a connection");
            sent += more;
            all.extend(taken);
        }
        (sent, all)
    });
    let (sent, latencies) = latencies;
    println!("load\tsent\t{sent}");
    println!("load\trps\t{}", latencies.len() as f64 / seconds as f64);
    load::percentiles("short", latencies);
    true
}

/// Runs `serve/turul`, `serve/echo`, `serve/mixed` or another echo series on this build's backend until standard input closes. Connections are spawned from the thread in
/// `block_on`, which is no worker, so a runtime whose tasks have owners gives them out in turn.
pub fn serve(series: &str, flavour: &str, workers: usize) -> bool {
    #[cfg(feature = "native")]
    if series == "echo-direct" {
        return echo_direct(flavour, workers);
    }
    let known = [
        "turul",
        "echo",
        "echo-counted",
        "echo-timed",
        "echo-work",
        "mixed",
    ];
    if !known.contains(&series) {
        return false;
    }
    let runtime = Arc::new(crate::runtime(flavour, workers));
    let handle = runtime.handle();
    #[cfg(feature = "counters")]
    let counted = {
        let runtime = Arc::clone(&runtime);
        move || runtime.counts()
    };
    #[cfg(not(feature = "counters"))]
    let counted = Vec::new;
    runtime.block_on(async {
        let listener = TcpListener::bind(([127, 0, 0, 1], 0).into())
            .await
            .expect("binds");
        serve::announce(listener.local_addr().expect("an address").port(), counted);
        loop {
            let (stream, _) = listener.accept().await.expect("accepts");
            match series {
                "echo" => drop(handle.spawn(serve::echo(stream))),
                "echo-counted" => drop(handle.spawn(serve::echo_counted(stream))),
                "echo-work" => drop(handle.spawn(serve::echo_work(stream))),
                "mixed" => drop(handle.spawn(serve::mixed(Turul(handle.clone()), stream))),
                "echo-timed" => drop(handle.spawn(echo_timed(handle.clone(), stream))),
                _ => drop(handle.spawn(serve::connection(Turul(handle.clone()), stream))),
            }
        }
    })
}

impl skew::Spawn for Turul {
    fn spawn(&self, future: impl Future<Output = ()> + Send + 'static) {
        drop(self.0.spawn(future));
    }
}

/// Runs `skew/<series>/<policy>/<load>` (the part after `skew/`): the series is `turul` (the shared policy only, on this
/// build's backend) or, on the native build, `executor`. Returns false if the name is not understood.
pub fn skew(workload: &str, flavour: &str, workers: usize) -> bool {
    let parts: Vec<&str> = workload.split('/').collect();
    let [series, policy, load] = parts.as_slice() else {
        return false;
    };
    let (Some(policy), Ok(load)) = (Policy::parse(policy), load.parse::<f64>()) else {
        return false;
    };
    LABEL
        .set((format!("skew/{workload}"), flavour.to_owned()))
        .expect("one run a process");
    if *series == "turul" && policy == Policy::Shared {
        let runtime = crate::runtime("mt", workers);
        let handle = runtime.handle();
        skew::run(
            policy,
            load,
            Some(Turul(handle)),
            Vec::new(),
            workers,
            emit,
            skew::compute,
        );
        return true;
    }
    #[cfg(feature = "native")]
    if *series == "executor" {
        direct::skew(policy, load, workers, emit);
        return true;
    }
    false
}

/// Runs `lifecycle/<series>` (the part after `lifecycle/`): repeated creation and destruction of an executor holding
/// tasks that are waiting and tasks that were never polled, on the native build. Returns false if the name is not
/// understood.
pub fn lifecycle(workload: &str, flavour: &str) -> bool {
    LABEL
        .set((format!("lifecycle/{workload}"), flavour.to_owned()))
        .expect("one run a process");
    run_lifecycle(workload)
}

#[cfg(feature = "native")]
fn run_lifecycle(series: &str) -> bool {
    direct::lifecycle(series, emit)
}

#[cfg(not(feature = "native"))]
fn run_lifecycle(_series: &str) -> bool {
    false
}

/// Runs the workload named `workload` (the part after `sched/`). Returns false if the name is not understood.
pub fn run(workload: &str, flavour: &str, workers: usize) -> bool {
    if workload == "local" {
        LABEL
            .set((format!("sched/{workload}"), flavour.to_owned()))
            .expect("one run a process");
        return run_local(flavour);
    }
    let mut parts = workload.splitn(2, '/');
    let (series, rest) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
    let Some(spec) = Spec::parse(rest) else {
        return false;
    };
    LABEL
        .set((format!("sched/{workload}"), flavour.to_owned()))
        .expect("one run a process");
    if series == "turul" {
        let runtime = crate::runtime(flavour, workers);
        let handle = runtime.handle();
        runtime.block_on(sites::run(Turul(handle), spec, emit));
        return true;
    }
    run_direct(series, spec, flavour, workers)
}

#[cfg(feature = "native")]
fn run_local(flavour: &str) -> bool {
    assert_eq!(flavour, "ct", "the local executor runs on one thread");
    direct::local_floor(emit);
    true
}

#[cfg(not(feature = "native"))]
fn run_local(_flavour: &str) -> bool {
    false
}

#[cfg(feature = "native")]
fn run_direct(series: &str, spec: Spec, flavour: &str, workers: usize) -> bool {
    assert_eq!(
        flavour, "mt",
        "the direct executors are measured with workers only"
    );
    direct::run(series, spec, workers, emit)
}

#[cfg(not(feature = "native"))]
fn run_direct(_series: &str, _spec: Spec, _flavour: &str, _workers: usize) -> bool {
    false
}

#[cfg(feature = "native")]
mod direct {
    use std::cell::Cell;
    use std::future::Future;
    use std::ops::Deref;
    use std::pin::Pin;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex, MutexGuard, PoisonError, TryLockError};
    use std::task::{Context, Poll, Waker};

    use async_executor::{Executor, StaticExecutor, Task};

    use crate::sites::{self, Rt, Spec};

    #[derive(Clone)]
    struct Ordinary {
        executor: Arc<Executor<'static>>,
        batch: usize,
    }

    impl Rt for Ordinary {
        type Join<T: Send + 'static> = Task<T>;

        fn spawn<T: Send + 'static>(
            &self,
            future: impl Future<Output = T> + Send + 'static,
        ) -> Task<T> {
            self.executor.spawn(future)
        }

        fn detach<T: Send + 'static>(join: Task<T>) {
            join.detach();
        }

        fn batch_size(&self) -> usize {
            self.batch
        }

        fn spawn_batch<T: Send + 'static, F: Future<Output = T> + Send + 'static>(
            &self,
            futures: Vec<F>,
        ) -> Vec<Task<T>> {
            let mut tasks = Vec::with_capacity(futures.len());
            self.executor.spawn_many(futures, &mut tasks);
            tasks
        }
    }

    #[derive(Clone)]
    struct Static(&'static StaticExecutor);

    impl Rt for Static {
        type Join<T: Send + 'static> = Task<T>;

        fn spawn<T: Send + 'static>(
            &self,
            future: impl Future<Output = T> + Send + 'static,
        ) -> Task<T> {
            self.0.spawn(future)
        }

        fn detach<T: Send + 'static>(join: Task<T>) {
            join.detach();
        }
    }

    #[derive(Clone)]
    struct RoundRobin {
        executors: Arc<Vec<Arc<Executor<'static>>>>,
        next: Arc<AtomicUsize>,
    }

    impl Rt for RoundRobin {
        type Join<T: Send + 'static> = Task<T>;

        fn spawn<T: Send + 'static>(
            &self,
            future: impl Future<Output = T> + Send + 'static,
        ) -> Task<T> {
            let at = self.next.fetch_add(1, Ordering::Relaxed) % self.executors.len();
            self.executors[at].spawn(future)
        }

        fn detach<T: Send + 'static>(join: Task<T>) {
            join.detach();
        }
    }

    thread_local! {
        /// The index of the worker the current thread is, for the series that keep a registry or an executor for each worker.
        static WORKER: Cell<Option<usize>> = const { Cell::new(None) };
    }

    /// Where a task's entry in a registry goes.
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Choice {
        /// The spawning worker's own shard; a spawner outside the workers takes the shards in turn from one shared counter.
        Spawner,
        /// The next shard in turn, from a counter each thread keeps for itself.
        Rotating,
        /// A hash of the task's own address, taken at its first poll.
        Hashed,
        /// The next shard in turn, from one counter every thread shares.
        Counter,
        /// The shard of the worker that first polls the task.
        Poller,
        /// A single shard, which is one lock for every spawn and every completion.
        One,
    }

    const DEFAULT_SHARDS: usize = 16;

    static ROTOR_SEED: AtomicUsize = AtomicUsize::new(0);

    thread_local! {
        /// The next shard in turn for this thread, each thread starting at its own place.
        static ROTOR: Cell<usize> = Cell::new(ROTOR_SEED.fetch_add(5, Ordering::Relaxed));
    }

    #[derive(Default)]
    struct Shard {
        wakers: Vec<Option<Waker>>,
        free: Vec<usize>,
        inserts: u64,
        acquisitions: u64,
        contended: u64,
        live: usize,
        peak: usize,
    }

    impl Shard {
        fn insert(&mut self, waker: Option<Waker>) -> usize {
            self.inserts += 1;
            self.live += 1;
            self.peak = self.peak.max(self.live);
            if let Some(index) = self.free.pop() {
                self.wakers[index] = waker;
                index
            } else {
                self.wakers.push(waker);
                self.wakers.len() - 1
            }
        }

        fn remove(&mut self, index: usize) {
            self.wakers[index] = None;
            self.free.push(index);
            self.live -= 1;
        }
    }

    /// A list of task wakers in mutexes, with a count in each of the acquisitions that found the lock held. It records
    /// tasks and does not implement shutdown.
    struct Registry {
        shards: Vec<Mutex<Shard>>,
        next: AtomicUsize,
        choice: Choice,
    }

    impl Registry {
        fn new(choice: Choice, shards: usize) -> Self {
            Self {
                shards: (0..shards).map(|_| Mutex::new(Shard::default())).collect(),
                next: AtomicUsize::new(0),
                choice,
            }
        }

        /// What the spawner decides: for the choices made at the spawn, the shard; for the others, nothing.
        fn hint(&self) -> usize {
            match self.choice {
                Choice::Spawner => WORKER
                    .get()
                    .unwrap_or_else(|| self.next.fetch_add(1, Ordering::Relaxed)),
                Choice::Rotating => ROTOR.with(|rotor| {
                    let at = rotor.get();
                    rotor.set(at.wrapping_add(1));
                    at
                }),
                Choice::Counter => self.next.fetch_add(1, Ordering::Relaxed),
                Choice::Hashed | Choice::Poller | Choice::One => 0,
            }
        }

        /// The shard for a task at its first poll.
        fn choose(&self, hint: usize, waker: &Waker) -> usize {
            let count = self.shards.len();
            match self.choice {
                Choice::Hashed => {
                    let address = u64::try_from(waker.data().addr() >> 4).unwrap_or(0);
                    usize::try_from(address.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 32).unwrap_or(0)
                        % count
                }
                Choice::Poller => WORKER.get().unwrap_or(hint) % count,
                Choice::One => 0,
                Choice::Spawner | Choice::Rotating | Choice::Counter => hint % count,
            }
        }

        fn lock(&self, shard: usize) -> MutexGuard<'_, Shard> {
            let mut guard = match self.shards[shard].try_lock() {
                Ok(guard) => guard,
                Err(TryLockError::WouldBlock) => {
                    let mut guard = self.shards[shard]
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner);
                    guard.contended += 1;
                    guard
                }
                Err(TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
            };
            guard.acquisitions += 1;
            guard
        }

        /// Prints how the registrations spread over the shards and how often an acquisition found its lock held.
        fn report(&self, emit: fn(&str, f64)) {
            let totals: Vec<(u64, u64, u64, usize)> = (0..self.shards.len())
                .map(|shard| {
                    let guard = self.lock(shard);
                    (
                        guard.inserts,
                        guard.acquisitions,
                        guard.contended,
                        guard.peak,
                    )
                })
                .collect();
            let inserts: u64 = totals.iter().map(|shard| shard.0).sum();
            let acquisitions: u64 = totals.iter().map(|shard| shard.1).sum();
            let contended: u64 = totals.iter().map(|shard| shard.2).sum();
            let busiest = totals.iter().map(|shard| shard.0).max().unwrap_or(0);
            let peak = totals.iter().map(|shard| shard.3).max().unwrap_or(0);
            emit(
                "registry_shards_used",
                totals.iter().filter(|shard| shard.0 > 0).count() as f64,
            );
            emit(
                "registry_busiest_shard_pct",
                100.0 * busiest as f64 / inserts.max(1) as f64,
            );
            emit(
                "registry_contended_pct",
                100.0 * contended as f64 / acquisitions.max(1) as f64,
            );
            emit("registry_peak_live", peak as f64);
        }
    }

    pin_project_lite::pin_project! {
        /// A task body that lists its waker in a registry while it lives.
        struct Registered<F, H: Deref<Target = Registry>> {
            #[pin]
            inner: F,
            registry: H,
            hint: usize,
            slot: Option<(usize, usize)>,
        }

        impl<F, H: Deref<Target = Registry>> PinnedDrop for Registered<F, H> {
            fn drop(this: Pin<&mut Self>) {
                let this = this.project();
                if let Some((shard, index)) = *this.slot {
                    this.registry.lock(shard).remove(index);
                }
            }
        }
    }

    impl<F: Future, H: Deref<Target = Registry>> Future for Registered<F, H> {
        type Output = F::Output;

        fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<F::Output> {
            let this = self.project();
            if this.slot.is_none() {
                let shard = this.registry.choose(*this.hint, cx.waker());
                let index = this.registry.lock(shard).insert(Some(cx.waker().clone()));
                *this.slot = Some((shard, index));
            }
            this.inner.poll(cx)
        }
    }

    /// The static executor with a registry, held either by a reference count (`Arc`) or by a leaked reference.
    #[derive(Clone)]
    struct Tracked<H> {
        executor: &'static StaticExecutor,
        registry: H,
    }

    impl<H: Deref<Target = Registry> + Clone + Send + Sync + 'static> Rt for Tracked<H> {
        type Join<T: Send + 'static> = Task<T>;

        fn spawn<T: Send + 'static>(
            &self,
            future: impl Future<Output = T> + Send + 'static,
        ) -> Task<T> {
            self.executor.spawn(Registered {
                inner: future,
                registry: self.registry.clone(),
                hint: self.registry.hint(),
                slot: None,
            })
        }

        fn detach<T: Send + 'static>(join: Task<T>) {
            join.detach();
        }
    }

    pin_project_lite::pin_project! {
        /// A task body that carries two clones of one shared reference count, as the ordinary executor's task does.
        struct Counted<F> {
            #[pin]
            inner: F,
            _first: Arc<Registry>,
            _second: Arc<Registry>,
        }
    }

    impl<F: Future> Future for Counted<F> {
        type Output = F::Output;

        fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<F::Output> {
            self.project().inner.poll(cx)
        }
    }

    /// The static executor and nothing else but two clones of a shared reference count for each task: prices the count
    /// alone.
    #[derive(Clone)]
    struct StaticCounted {
        executor: &'static StaticExecutor,
        shared: Arc<Registry>,
    }

    impl Rt for StaticCounted {
        type Join<T: Send + 'static> = Task<T>;

        fn spawn<T: Send + 'static>(
            &self,
            future: impl Future<Output = T> + Send + 'static,
        ) -> Task<T> {
            self.executor.spawn(Counted {
                inner: future,
                _first: Arc::clone(&self.shared),
                _second: Arc::clone(&self.shared),
            })
        }

        fn detach<T: Send + 'static>(join: Task<T>) {
            join.detach();
        }
    }

    pin_project_lite::pin_project! {
        /// A task body that frees its slot in a single list when it ends and carries two clones of a shared count.
        struct Slotted<F> {
            #[pin]
            inner: F,
            registry: Arc<Registry>,
            _second: Arc<Registry>,
            index: usize,
        }

        impl<F> PinnedDrop for Slotted<F> {
            fn drop(this: Pin<&mut Self>) {
                let this = this.project();
                this.registry.lock(0).remove(*this.index);
            }
        }
    }

    impl<F: Future> Future for Slotted<F> {
        type Output = F::Output;

        fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<F::Output> {
            self.project().inner.poll(cx)
        }
    }

    /// The static executor given the ordinary executor's structure and nothing else of it: one lock held across the
    /// spawn (which pushes to the run queue and wakes a sleeping worker), the same lock taken again when the task ends,
    /// and two clones of one shared reference count.
    #[derive(Clone)]
    struct StaticLocked {
        executor: &'static StaticExecutor,
        shared: Arc<Registry>,
    }

    impl Rt for StaticLocked {
        type Join<T: Send + 'static> = Task<T>;

        fn spawn<T: Send + 'static>(
            &self,
            future: impl Future<Output = T> + Send + 'static,
        ) -> Task<T> {
            let mut list = self.shared.lock(0);
            let index = list.insert(None);
            let task = self.executor.spawn(Slotted {
                inner: future,
                registry: Arc::clone(&self.shared),
                _second: Arc::clone(&self.shared),
                index,
            });
            drop(list);
            task
        }

        fn detach<T: Send + 'static>(join: Task<T>) {
            join.detach();
        }
    }

    /// The reclaimable executor of `turul-rt-executor`, with one registry shard for each worker.
    #[derive(Clone)]
    struct Reclaimable(Arc<turul_rt_executor::Executor>);

    impl Rt for Reclaimable {
        type Join<T: Send + 'static> = Task<T>;

        fn spawn<T: Send + 'static>(
            &self,
            future: impl Future<Output = T> + Send + 'static,
        ) -> Task<T> {
            self.0.spawn(future)
        }

        fn detach<T: Send + 'static>(join: Task<T>) {
            join.detach();
        }
    }

    #[derive(Clone)]
    struct Owned {
        executors: Arc<Vec<Arc<Executor<'static>>>>,
        next: Arc<AtomicUsize>,
    }

    impl Rt for Owned {
        type Join<T: Send + 'static> = Task<T>;

        fn spawn<T: Send + 'static>(
            &self,
            future: impl Future<Output = T> + Send + 'static,
        ) -> Task<T> {
            let at = WORKER
                .get()
                .unwrap_or_else(|| self.next.fetch_add(1, Ordering::Relaxed))
                % self.executors.len();
            self.executors[at].spawn(future)
        }

        fn detach<T: Send + 'static>(join: Task<T>) {
            join.detach();
        }
    }

    /// Worker threads that run `executor` for the life of the process.
    fn workers(executor: &Arc<Executor<'static>>, count: usize) {
        for _ in 0..count {
            let executor = Arc::clone(executor);
            std::thread::spawn(move || {
                async_io::block_on(executor.run(std::future::pending::<()>()));
            });
        }
    }

    impl crate::skew::Spawn for Arc<Executor<'static>> {
        fn spawn(&self, future: impl Future<Output = ()> + Send + 'static) {
            Executor::spawn(self, future).detach();
        }
    }

    /// Spawn and join on one thread with `async-executor`'s local executor, which holds tasks that are not `Send` and
    /// shares nothing between threads: the floor for a design whose tasks never move.
    pub fn local_floor(emit: fn(&str, f64)) {
        let executor = async_executor::LocalExecutor::new();
        async_io::block_on(executor.run(async {
            for round in 0..220 {
                let began = std::time::Instant::now();
                let joins: Vec<_> = (0..1000usize)
                    .map(|index| executor.spawn(async move { index }))
                    .collect();
                let spawned = std::time::Instant::now();
                for (index, join) in joins.into_iter().enumerate() {
                    assert_eq!(join.await, index);
                }
                let done = std::time::Instant::now();
                if round >= 20 {
                    emit("ns_per_task", (done - began).as_secs_f64() * 1e6);
                    emit("spawn_ns_per_task", (spawned - began).as_secs_f64() * 1e6);
                    emit("join_ns_per_task", (done - spawned).as_secs_f64() * 1e6);
                }
            }
        }));
    }

    pub fn skew(policy: crate::skew::Policy, load: f64, count: usize, emit: fn(&str, f64)) {
        let shared = Arc::new(Executor::new());
        let locals: Vec<_> = (0..count).map(|_| Arc::new(Executor::new())).collect();
        if policy == crate::skew::Policy::Shared {
            workers(&shared, count);
        } else if policy == crate::skew::Policy::Spill {
            for local in &locals {
                let (local, shared) = (Arc::clone(local), Arc::clone(&shared));
                std::thread::spawn(move || {
                    async_io::block_on(local.run(shared.run(std::future::pending::<()>())));
                });
            }
        } else {
            for executor in &locals {
                workers(executor, 1);
            }
        }
        crate::skew::run(
            policy,
            load,
            Some(shared),
            locals,
            count,
            emit,
            crate::skew::compute,
        );
    }

    const CYCLES: usize = 400;
    const WARM_CYCLES: usize = 100;
    const TASKS_PER_CYCLE: usize = 1000;
    const POLLED_PER_CYCLE: usize = TASKS_PER_CYCLE / 2;

    /// Counts the futures that are dropped.
    struct Dropped(Arc<AtomicUsize>);

    impl Drop for Dropped {
        fn drop(&mut self) {
            self.0.fetch_add(1, Ordering::Relaxed);
        }
    }

    fn waiting(dropped: &Arc<AtomicUsize>) -> impl Future<Output = ()> + Send + 'static {
        let guard = Dropped(Arc::clone(dropped));
        async move {
            let _guard = guard;
            std::future::pending::<()>().await;
        }
    }

    /// Creates an executor 400 times; each holds 1,000 tasks that wait for ever, half of them polled and half never
    /// polled, and is then dropped (the static executor cannot be: it is abandoned). Reports how many futures were
    /// dropped, how much the process grew a cycle, and the time a cycle takes.
    pub fn lifecycle(series: &str, emit: fn(&str, f64)) -> bool {
        let dropped = Arc::new(AtomicUsize::new(0));
        let mut resident_after_warm_up = 0;
        for cycle in 0..CYCLES {
            let began = std::time::Instant::now();
            match series {
                "reclaimable" | "reclaimable-local" => {
                    let executor = if series == "reclaimable" {
                        turul_rt_executor::Executor::new(4)
                    } else {
                        turul_rt_executor::Executor::with_local_queues(4)
                    };
                    for _ in 0..TASKS_PER_CYCLE {
                        executor.spawn(waiting(&dropped)).detach();
                    }
                    for _ in 0..POLLED_PER_CYCLE {
                        executor.try_tick();
                    }
                    drop(executor);
                }
                "executor" => {
                    let executor = Executor::new();
                    for _ in 0..TASKS_PER_CYCLE {
                        executor.spawn(waiting(&dropped)).detach();
                    }
                    for _ in 0..POLLED_PER_CYCLE {
                        executor.try_tick();
                    }
                    drop(executor);
                }
                "static" => {
                    let executor: &'static StaticExecutor = Executor::new().leak();
                    for _ in 0..TASKS_PER_CYCLE {
                        executor.spawn(waiting(&dropped)).detach();
                    }
                    for _ in 0..POLLED_PER_CYCLE {
                        executor.try_tick();
                    }
                }
                _ => return false,
            }
            if cycle >= WARM_CYCLES {
                emit("ns_per_cycle", began.elapsed().as_secs_f64() * 1e9);
            }
            if cycle + 1 == WARM_CYCLES {
                resident_after_warm_up = crate::resident_kib();
            }
        }
        let grown = crate::resident_kib().saturating_sub(resident_after_warm_up);
        emit(
            "resident_kib_per_cycle",
            grown as f64 / (CYCLES - WARM_CYCLES) as f64,
        );
        emit(
            "futures_dropped_pct",
            100.0 * dropped.load(Ordering::Relaxed) as f64 / (CYCLES * TASKS_PER_CYCLE) as f64,
        );
        true
    }

    /// Worker threads that run the static `executor` for the life of the process, each knowing its own index.
    fn static_workers(executor: &'static StaticExecutor, count: usize) {
        for index in 0..count {
            std::thread::spawn(move || {
                WORKER.set(Some(index));
                async_io::block_on(executor.run(std::future::pending::<()>()));
            });
        }
    }

    /// Reads `tracked[-spawner|-rotating|-hashed|-counter|-poller|-one][-leaked][-s<shards>]`.
    fn parse_tracked(series: &str) -> Option<(Choice, bool, usize)> {
        let mut parts = series.split('-');
        if parts.next() != Some("tracked") {
            return None;
        }
        let (mut choice, mut leaked, mut shards) = (Choice::Spawner, false, DEFAULT_SHARDS);
        for part in parts {
            match part {
                "spawner" => choice = Choice::Spawner,
                "rotating" => choice = Choice::Rotating,
                "hashed" => choice = Choice::Hashed,
                "counter" => choice = Choice::Counter,
                "poller" => choice = Choice::Poller,
                "one" => choice = Choice::One,
                "leaked" => leaked = true,
                other => shards = other.strip_prefix('s')?.parse().ok().filter(|n| *n > 0)?,
            }
        }
        if choice == Choice::One {
            shards = 1;
        }
        Some((choice, leaked, shards))
    }

    fn run_tracked<H: Deref<Target = Registry> + Clone + Send + Sync + 'static>(
        executor: &'static StaticExecutor,
        registry: H,
        spec: Spec,
        emit: fn(&str, f64),
    ) {
        let rt = Tracked {
            executor,
            registry: registry.clone(),
        };
        async_io::block_on(sites::run(rt, spec, emit));
        registry.report(emit);
    }

    pub fn run(series: &str, spec: Spec, count: usize, emit: fn(&str, f64)) -> bool {
        match series {
            "executor" | "many8" | "many32" | "many128" | "many1000" => {
                let batch = series
                    .strip_prefix("many")
                    .map_or(1, |n| n.parse().expect("a batch size"));
                let executor = Arc::new(Executor::new());
                workers(&executor, count);
                async_io::block_on(sites::run(Ordinary { executor, batch }, spec, emit));
            }
            "static" => {
                let executor: &'static StaticExecutor = Executor::new().leak();
                static_workers(executor, count);
                async_io::block_on(sites::run(Static(executor), spec, emit));
            }
            "static-counted" | "static-locked" => {
                let executor: &'static StaticExecutor = Executor::new().leak();
                static_workers(executor, count);
                let shared = Arc::new(Registry::new(Choice::One, 1));
                if series == "static-counted" {
                    async_io::block_on(sites::run(StaticCounted { executor, shared }, spec, emit));
                } else {
                    let rt = StaticLocked {
                        executor,
                        shared: Arc::clone(&shared),
                    };
                    async_io::block_on(sites::run(rt, spec, emit));
                    shared.report(emit);
                }
            }
            tracked if tracked.starts_with("tracked") => {
                let Some((choice, leaked, shards)) = parse_tracked(tracked) else {
                    return false;
                };
                let executor: &'static StaticExecutor = Executor::new().leak();
                static_workers(executor, count);
                let registry = Registry::new(choice, shards);
                if leaked {
                    let registry: &'static Registry = Box::leak(Box::new(registry));
                    run_tracked(executor, registry, spec, emit);
                } else {
                    run_tracked(executor, Arc::new(registry), spec, emit);
                }
            }
            "reclaimable" | "reclaimable-local" => {
                use turul_rt_executor::Executor as Own;
                let executor = Arc::new(match series {
                    "reclaimable" => Own::new(count),
                    _ => Own::with_local_queues(count),
                });
                for _ in 0..count {
                    let run = executor.run();
                    std::thread::spawn(move || async_io::block_on(run));
                }
                async_io::block_on(sites::run(Reclaimable(executor), spec, emit));
            }
            "owned" => {
                let executors: Vec<_> = (0..count).map(|_| Arc::new(Executor::new())).collect();
                for (index, executor) in executors.iter().enumerate() {
                    let executor = Arc::clone(executor);
                    std::thread::spawn(move || {
                        WORKER.set(Some(index));
                        async_io::block_on(executor.run(std::future::pending::<()>()));
                    });
                }
                let rt = Owned {
                    executors: Arc::new(executors),
                    next: Arc::default(),
                };
                async_io::block_on(sites::run(rt, spec, emit));
            }
            "roundrobin" => {
                let executors: Vec<_> = (0..count).map(|_| Arc::new(Executor::new())).collect();
                for executor in &executors {
                    workers(executor, 1);
                }
                let rt = RoundRobin {
                    executors: Arc::new(executors),
                    next: Arc::default(),
                };
                async_io::block_on(sites::run(rt, spec, emit));
            }
            _ => return false,
        }
        true
    }
}
