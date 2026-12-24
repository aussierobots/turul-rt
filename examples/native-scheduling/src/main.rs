//! Sets how the native backend runs tasks, in code. None of it has to be set: `#[turul_rt::main]` alone starts Turul
//! Native with a worker for each processor. What code sets comes before the environment and the defaults, and a setting
//! that cannot apply is an error. The native backend's own settings are experimental.

use turul_rt::native::{Driver, Options, Scheduler, Turn};
use turul_rt::prelude::*;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // What is set here is the native backend's, so the backend is named too, whatever the environment says.
    let runtime = Runtime::builder()
        .backend("native")
        .worker_threads(2)
        .native(
            Options::new()
                .scheduler(Scheduler::WorkerLocalWatched)
                .driver(Driver::Reactor)
                .turn(Turn::Adaptive(Duration::from_micros(500)))
                .admit_shared(true),
        )
        .build()?;

    let total = runtime.block_on(async {
        let handle = RuntimeHandle::current();
        let squares: Vec<_> = (1..=5u64)
            .map(|n| handle.spawn(async move { n * n }))
            .collect();
        let mut total = 0;
        for square in squares {
            total += square.await?;
        }
        Ok::<_, JoinError>(total)
    })?;
    assert_eq!(total, 55);
    println!(
        "on the {} backend, the squares of 1 to 5 add up to {total}",
        runtime.backend()
    );

    // A runtime without worker threads has none for this driver to serve, so asking for both is refused.
    let refused = Runtime::builder()
        .backend("native")
        .current_thread()
        .native(Options::new().driver(Driver::MioFew))
        .build();
    let error = refused.err().ok_or("the driver was not refused")?;
    println!("refused: {error}");
    Ok(())
}
