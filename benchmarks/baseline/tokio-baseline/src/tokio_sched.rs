//! The scheduler study on plain tokio, through the same `sites` driver as the turul-rt harness.

use std::future::Future;
use std::sync::OnceLock;

use crate::rpc;
use crate::sites::{self, Joined, Rt, Spec};
use crate::skew::{self, Policy};

static LABEL: OnceLock<(String, String)> = OnceLock::new();

fn emit(unit: &str, value: f64) {
    let (workload, flavour) = LABEL.get().expect("the label is set before a run");
    println!("{workload}\t{flavour}\t{unit}\t{value}");
}

#[derive(Clone)]
struct Tokio(tokio::runtime::Handle);

impl Rt for Tokio {
    type Join<T: Send + 'static> = Joined<tokio::task::JoinHandle<T>>;

    fn spawn<T: Send + 'static>(
        &self,
        future: impl Future<Output = T> + Send + 'static,
    ) -> Self::Join<T> {
        Joined(self.0.spawn(future))
    }
}

/// Spawn and join on one thread with tokio's `LocalSet`, which holds tasks that are not `Send`: the floor tokio offers a
/// design whose tasks never move.
fn local_floor(runtime: &tokio::runtime::Runtime) {
    let local = tokio::task::LocalSet::new();
    local.block_on(runtime, async {
        for round in 0..220 {
            let began = std::time::Instant::now();
            let joins: Vec<_> = (0..1000usize)
                .map(|index| tokio::task::spawn_local(async move { index }))
                .collect();
            let spawned = std::time::Instant::now();
            for (index, join) in joins.into_iter().enumerate() {
                assert_eq!(join.await.expect("a task ran"), index);
            }
            let done = std::time::Instant::now();
            if round >= 20 {
                emit("ns_per_task", (done - began).as_secs_f64() * 1e6);
                emit("spawn_ns_per_task", (spawned - began).as_secs_f64() * 1e6);
                emit("join_ns_per_task", (done - spawned).as_secs_f64() * 1e6);
            }
        }
    });
}

/// Runs `sched/tokio/<site>/<completion>/<shape>`, or `sched/local` for the local-set floor.
pub fn run(workload: &str, flavour: &str, runtime: &tokio::runtime::Runtime) -> bool {
    if workload == "local" {
        LABEL
            .set((format!("sched/{workload}"), flavour.to_owned()))
            .expect("one run a process");
        local_floor(runtime);
        return true;
    }
    let Some(spec) = workload.strip_prefix("tokio/").and_then(Spec::parse) else {
        return false;
    };
    LABEL
        .set((format!("sched/{workload}"), flavour.to_owned()))
        .expect("one run a process");
    runtime.block_on(sites::run(Tokio(runtime.handle().clone()), spec, emit));
    true
}

impl skew::Spawn for tokio::runtime::Handle {
    fn spawn(&self, future: impl Future<Output = ()> + Send + 'static) {
        tokio::runtime::Handle::spawn(self, future);
    }
}

/// Runs `skew/tokio/<policy>/<load>`: the shared policy on one multi-thread runtime, the others on one current-thread
/// runtime for each worker, each on its own thread.
pub fn skew(workload: &str, flavour: &str, workers: usize) -> bool {
    let parts: Vec<&str> = workload.split('/').collect();
    let ["tokio", policy, load] = parts.as_slice() else {
        return false;
    };
    let (Some(policy), Ok(load)) = (Policy::parse(policy), load.parse::<f64>()) else {
        return false;
    };
    LABEL
        .set((format!("skew/{workload}"), flavour.to_owned()))
        .expect("one run a process");
    if policy == Policy::Shared {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(workers)
            .enable_all()
            .build()
            .expect("a runtime");
        skew::run(
            policy,
            load,
            Some(runtime.handle().clone()),
            Vec::new(),
            workers,
            emit,
            skew::compute,
        );
        return true;
    }
    let locals: Vec<_> = (0..workers)
        .map(|_| {
            let (send, receive) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .expect("a runtime");
                send.send(runtime.handle().clone())
                    .expect("the handle is sent");
                runtime.block_on(std::future::pending::<()>());
            });
            receive.recv().expect("a handle")
        })
        .collect();
    skew::run(policy, load, None, locals, workers, emit, skew::compute);
    true
}

impl rpc::Cancel for Tokio {
    type Task = tokio::task::JoinHandle<usize>;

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

/// Runs `rpc/<workload>` (the part after `rpc/`). Returns false if the name is not understood.
pub fn rpc(
    workload: &str,
    flavour: &str,
    workers: usize,
    runtime: &tokio::runtime::Runtime,
    blocks: Option<fn() -> u64>,
) -> bool {
    LABEL
        .set((format!("rpc/{workload}"), flavour.to_owned()))
        .expect("one run a process");
    if let Some(load) = workload.strip_prefix("mixed/") {
        let Ok(load) = load.parse::<f64>() else {
            return false;
        };
        skew::run(
            Policy::Shared,
            load,
            Some(runtime.handle().clone()),
            Vec::new(),
            workers,
            emit,
            rpc::mixed(),
        );
        return true;
    }
    runtime.block_on(rpc::run(
        Tokio(runtime.handle().clone()),
        workload,
        blocks,
        emit,
    ))
}
