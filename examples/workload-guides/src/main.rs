//! A small agent-like job that says nothing about how it is run, so that the workload guides' variables decide it:
//! a status call, a computing call, a call that blocks, admitted work and work that ends with its owner.

use std::future::pending;

use turul_rt::TaskClass;
use turul_rt::prelude::*;

#[turul_rt::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let handle = RuntimeHandle::current();
    for class in [TaskClass::Control, TaskClass::Cpu] {
        println!("{class:?} tasks run apart: {}", handle.schedules(class));
    }

    let status = handle
        .task()
        .class(TaskClass::Control)
        .spawn(async { "ready" });
    let computed = handle
        .task()
        .class(TaskClass::Cpu)
        .spawn(async { (1..=1_000u64).sum::<u64>() });
    assert_eq!(status.await?, "ready");
    assert_eq!(computed.await?, 500_500);

    // Synchronous work, on a thread kept for it.
    let read = handle.spawn_blocking(|| std::thread::current().name().map(str::len))?;
    read.await?;

    let place = handle.try_reserve()?;
    handle.spawn(place.hold(async {})).await?;

    let scope = handle.scope();
    let waiting = scope.spawn(pending::<()>());
    drop(scope);
    assert!(matches!(waiting.await, Err(JoinError::Cancelled)));

    println!("done");
    Ok(())
}
