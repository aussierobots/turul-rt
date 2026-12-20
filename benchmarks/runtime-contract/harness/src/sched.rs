//! The scheduler study through the turul-rt contract and, on the native build, through `async-executor` used directly.
//! `sched/<series>/<site>/<completion>/<shape>` names a workload (see `sites`); the series is `turul` (the backend this
//! build measures) or, on the native build, `executor`, `static`, `roundrobin` or `many<N>`:
//!
//! - `executor`: `async-executor`'s ordinary executor, where every spawn and every completion takes one registry lock;
//! - `static`: its static executor, which has no registry and no shared reference count;
//! - `roundrobin`: one ordinary executor for each worker thread, each spawn going to the next in turn;
//! - `many<N>`: the ordinary executor, spawning through `spawn_many` in batches of N;
//! - `tracked`: the static executor with a registry of task wakers kept by the harness in sharded mutexes, which prices a
//!   registry that does not serialise every spawn and completion on one lock (it records tasks; it does not implement
//!   shutdown);
//! - `owned`: one ordinary executor for each worker thread; a task spawned from a worker goes to that worker's executor,
//!   one spawned from outside goes to the next in turn.

use std::future::Future;
use std::sync::OnceLock;

use crate::sites::{self, Joined, Rt, Spec};
use crate::skew::{self, Policy};

static LABEL: OnceLock<(String, String)> = OnceLock::new();

fn emit(unit: &str, value: f64) {
    let (workload, flavour) = LABEL.get().expect("the label is set before a run");
    println!("{workload}\t{flavour}\t{unit}\t{value}");
}

#[derive(Clone)]
struct Turul(turul_rt::RuntimeHandle);

impl Rt for Turul {
    type Join<T: Send + 'static> = Joined<turul_rt::JoinHandle<T>>;

    fn spawn<T: Send + 'static>(
        &self,
        future: impl Future<Output = T> + Send + 'static,
    ) -> Self::Join<T> {
        Joined(self.0.spawn(future))
    }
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
        skew::run(policy, load, Some(Turul(handle)), Vec::new(), workers, emit);
        return true;
    }
    #[cfg(feature = "native")]
    if *series == "executor" {
        direct::skew(policy, load, workers, emit);
        return true;
    }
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
    use std::pin::Pin;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex, PoisonError};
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

    const SHARDS: usize = 16;

    struct Shard {
        wakers: Vec<Option<Waker>>,
        free: Vec<usize>,
    }

    struct Registry {
        shards: Vec<Mutex<Shard>>,
        next: AtomicUsize,
    }

    impl Registry {
        fn new() -> Arc<Self> {
            Arc::new(Self {
                shards: (0..SHARDS)
                    .map(|_| {
                        Mutex::new(Shard {
                            wakers: Vec::new(),
                            free: Vec::new(),
                        })
                    })
                    .collect(),
                next: AtomicUsize::new(0),
            })
        }

        fn shard(&self) -> usize {
            WORKER
                .get()
                .unwrap_or_else(|| self.next.fetch_add(1, Ordering::Relaxed))
                % SHARDS
        }

        fn insert(&self, shard: usize, waker: Waker) -> usize {
            let mut shard = self.shards[shard]
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if let Some(index) = shard.free.pop() {
                shard.wakers[index] = Some(waker);
                index
            } else {
                shard.wakers.push(Some(waker));
                shard.wakers.len() - 1
            }
        }

        fn remove(&self, shard: usize, index: usize) {
            let mut shard = self.shards[shard]
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            shard.wakers[index] = None;
            shard.free.push(index);
        }
    }

    pin_project_lite::pin_project! {
        /// A task body that lists its waker in a registry while it lives.
        struct Registered<F> {
            #[pin]
            inner: F,
            registry: Arc<Registry>,
            shard: usize,
            slot: Option<usize>,
        }

        impl<F> PinnedDrop for Registered<F> {
            fn drop(this: Pin<&mut Self>) {
                let this = this.project();
                if let Some(slot) = *this.slot {
                    this.registry.remove(*this.shard, slot);
                }
            }
        }
    }

    impl<F: Future> Future for Registered<F> {
        type Output = F::Output;

        fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<F::Output> {
            let this = self.project();
            if this.slot.is_none() {
                *this.slot = Some(this.registry.insert(*this.shard, cx.waker().clone()));
            }
            this.inner.poll(cx)
        }
    }

    #[derive(Clone)]
    struct Tracked {
        executor: &'static StaticExecutor,
        registry: Arc<Registry>,
    }

    impl Rt for Tracked {
        type Join<T: Send + 'static> = Task<T>;

        fn spawn<T: Send + 'static>(
            &self,
            future: impl Future<Output = T> + Send + 'static,
        ) -> Task<T> {
            let shard = self.registry.shard();
            self.executor.spawn(Registered {
                inner: future,
                registry: Arc::clone(&self.registry),
                shard,
                slot: None,
            })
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
        crate::skew::run(policy, load, Some(shared), locals, count, emit);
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
                for _ in 0..count {
                    std::thread::spawn(move || {
                        async_io::block_on(executor.run(std::future::pending::<()>()));
                    });
                }
                async_io::block_on(sites::run(Static(executor), spec, emit));
            }
            "tracked" => {
                let executor: &'static StaticExecutor = Executor::new().leak();
                for index in 0..count {
                    std::thread::spawn(move || {
                        WORKER.set(Some(index));
                        async_io::block_on(executor.run(std::future::pending::<()>()));
                    });
                }
                let rt = Tracked {
                    executor,
                    registry: Registry::new(),
                };
                async_io::block_on(sites::run(rt, spec, emit));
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
