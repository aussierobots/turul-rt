//! The scheduler study on plain tokio, through the same `sites` driver as the turul-rt harness.

use std::future::Future;
use std::sync::OnceLock;

use crate::messages::{self, Link, Receive1, Send1};
use crate::rpc;
use crate::serve;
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

struct TokioChannel;

impl Link for TokioChannel {
    type Sender = tokio::sync::mpsc::Sender<u64>;
    type Receiver = tokio::sync::mpsc::Receiver<u64>;

    fn open() -> (Self::Sender, Self::Receiver) {
        tokio::sync::mpsc::channel(1)
    }
}

impl Send1 for tokio::sync::mpsc::Sender<u64> {
    async fn send(&self, value: u64) {
        tokio::sync::mpsc::Sender::send(self, value)
            .await
            .expect("the partner is there");
    }
}

impl Receive1 for tokio::sync::mpsc::Receiver<u64> {
    async fn receive(&mut self) -> u64 {
        self.recv().await.expect("a message")
    }
}

/// `msg/tokio/<link>/<placement>/<pairs>`, on plain tokio.
pub fn messages(workload: &str, flavour: &str, runtime: &tokio::runtime::Runtime) -> bool {
    let Some(("tokio", rest)) = workload.split_once('/') else {
        return false;
    };
    let Some((link, spec)) = messages::parse(rest) else {
        return false;
    };
    LABEL
        .set((format!("msg/{workload}"), flavour.to_owned()))
        .expect("one run a process");
    let rt = Tokio(runtime.handle().clone());
    let place: messages::Place = |_, spawn| spawn();
    match link {
        "frames" => runtime.block_on(messages::frames(rt, spec, Vec::new, emit)),
        "slot" => runtime.block_on(messages::run::<_, messages::Slot>(
            rt,
            spec,
            place,
            Vec::new,
            emit,
        )),
        "async-channel" => runtime.block_on(messages::run::<_, messages::AsyncChannel>(
            rt,
            spec,
            place,
            Vec::new,
            emit,
        )),
        "tokio" => runtime.block_on(messages::run::<_, TokioChannel>(
            rt,
            spec,
            place,
            Vec::new,
            emit,
        )),
        _ => return false,
    }
    true
}

impl serve::Stream for tokio::net::TcpStream {
    async fn read_frame(&mut self, frame: &mut [u8; serve::FRAME]) -> bool {
        tokio::io::AsyncReadExt::read_exact(self, frame)
            .await
            .is_ok()
    }

    async fn write_frame(&mut self, frame: &[u8; serve::FRAME]) -> bool {
        tokio::io::AsyncWriteExt::write_all(self, frame)
            .await
            .is_ok()
    }
}

/// `serve/tokio` on one work-stealing runtime, or `serve/tokio-per-core` on one current-thread runtime for each worker
/// with the connections given out in turn, until standard input closes.
pub fn serve(series: &str, workers: usize) -> bool {
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).expect("binds");
    let port = listener.local_addr().expect("an address").port();
    let adopt = |stream: std::net::TcpStream, handle: &tokio::runtime::Handle| {
        stream.set_nonblocking(true).expect("nonblocking");
        stream.set_nodelay(true).expect("nodelay");
        let rt = Tokio(handle.clone());
        handle.spawn(async move {
            let stream = tokio::net::TcpStream::from_std(stream).expect("registers");
            serve::connection(rt, stream).await;
        });
    };
    let runtimes: Vec<tokio::runtime::Handle> = match series {
        "tokio" => {
            let runtime = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(workers)
                .enable_all()
                .build()
                .expect("a runtime");
            let handle = runtime.handle().clone();
            std::mem::forget(runtime);
            vec![handle]
        }
        "tokio-per-core" => (0..workers)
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
                receive.recv().expect("the runtime started")
            })
            .collect(),
        _ => return false,
    };
    serve::announce(port, Vec::new);
    for (index, stream) in listener.incoming().enumerate() {
        adopt(stream.expect("accepts"), &runtimes[index % runtimes.len()]);
    }
    true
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
