//! Spawns tasks on a runtime, awaits their outputs, reads a panic back from a join error and aborts a task.

use std::future::pending;
#[cfg(feature = "native")]
use turul_rt_native as backend;
#[cfg(not(feature = "native"))]
use turul_rt_tokio as backend;

use backend::Runtime;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let runtime = Runtime::multi_thread(2)?;
    let handle = runtime.handle();

    runtime.block_on(async {
        // Each task runs on the runtime; awaiting its handle returns the output.
        let squares: Vec<_> = (1..=5u64)
            .map(|n| handle.spawn(async move { n * n }))
            .collect();
        let mut total = 0;
        for square in squares {
            total += square.await?;
        }
        assert_eq!(total, 55);
        println!("the squares of 1 to 5 add up to {total}");

        // A panic is captured. The error prints the panic message, and carries the payload to inspect or to re-raise.
        let failing = handle.spawn(async { panic!("the task failed on purpose") });
        let error = failing.await.expect_err("the task panicked");
        assert!(error.is_panic());
        println!("{error}");
        assert_eq!(
            error.to_string(),
            "task panicked: the task failed on purpose"
        );
        let payload = error.into_panic();
        assert_eq!(
            payload.downcast_ref::<&str>(),
            Some(&"the task failed on purpose")
        );

        // Aborting a task that is waiting makes its handle report a cancellation.
        let waiting = handle.spawn(pending::<()>());
        waiting.abort();
        assert!(
            waiting
                .await
                .expect_err("the task was aborted")
                .is_cancelled()
        );
        println!("the waiting task was cancelled");

        // The task context: inside a task, the current handle is the one that spawned it.
        let same = handle.spawn({
            let expected = handle.clone();
            async move { turul_rt::RuntimeHandle::current() == expected }
        });
        assert!(same.await?);
        Ok(())
    })
}
