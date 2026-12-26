//! What a spawn and join costs on Tokio, and what each thing a wrapper adds to it costs: run as
//! `spawn-allocations <variant>`, from inside a worker, 6 workers, batches of 1000 trivial tasks.
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::AtomicU64;
use std::sync::{Arc, Mutex};
use std::time::Instant;

/// About the size and shape of a record a task and its handle share: a result slot, flags and two wakers.
#[derive(Default)]
struct Record {
    _output: Mutex<Option<u64>>,
    _flags: [AtomicU64; 1],
    _wakers: [Mutex<Option<std::task::Waker>>; 2],
}

async fn round(variant: &str, shared: &Arc<AtomicU64>) -> (u128, u128) {
    let start = Instant::now();
    let mut joins = Vec::with_capacity(1000);
    for i in 0..1000u64 {
        let task = async move { i };
        joins.push(match variant {
            "plain" => tokio::spawn(task),
            // One extra allocation: the future boxed and erased.
            "boxed" => tokio::spawn(Box::pin(task) as Pin<Box<dyn Future<Output = u64> + Send>>),
            // One extra allocation: a record kept by the task and dropped with the handle.
            "record" => {
                let record = Arc::new(Record::default());
                tokio::spawn(async move {
                    let out = task.await;
                    drop(record);
                    out
                })
            }
            // Both, as a wrapped spawn has them.
            "both" => {
                let record = Arc::new(Record::default());
                tokio::spawn(Box::pin(async move {
                    let out = task.await;
                    drop(record);
                    out
                }) as Pin<Box<dyn Future<Output = u64> + Send>>)
            }
            // No extra allocation, but one count shared by every task, as a runtime handle cloned into each task is.
            "handle" => {
                let held = Arc::clone(shared);
                tokio::spawn(async move {
                    let out = task.await;
                    drop(held);
                    out
                })
            }
            other => panic!("unknown variant {other}"),
        });
    }
    let spawned = start.elapsed().as_nanos();
    for join in joins {
        join.await.expect("a task");
    }
    (spawned, start.elapsed().as_nanos() - spawned)
}

fn main() {
    let variant = std::env::args().nth(1).expect("a variant");
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(6)
        .enable_all()
        .build()
        .expect("a runtime");
    let (mut spawn, mut join) = (Vec::new(), Vec::new());
    runtime.block_on(async {
        tokio::spawn(async move {
            let shared = Arc::new(AtomicU64::new(0));
            for _ in 0..200 {
                round(&variant, &shared).await;
            }
            for _ in 0..2000 {
                let (s, j) = round(&variant, &shared).await;
                spawn.push(s);
                join.push(j);
            }
            spawn.sort_unstable();
            join.sort_unstable();
            println!("{variant}\tspawn_ns\t{:.1}\tjoin_ns\t{:.1}", spawn[1000] as f64 / 1000.0, join[1000] as f64 / 1000.0);
        })
        .await
        .expect("the driver");
    });
}
