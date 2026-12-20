//! A scope owns the tasks spawned through it. Cancelling it, or dropping it, cancels them; a child scope is cancelled
//! with its parent, and a child's cancellation does not reach the parent.

use std::future::pending;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(feature = "native")]
use turul_rt_native as backend;
#[cfg(not(feature = "native"))]
use turul_rt_tokio as backend;

use backend::Runtime;

/// Sets a flag when dropped, to show that a cancelled task's future is dropped.
struct OnDrop(Arc<AtomicBool>);

impl Drop for OnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let runtime = Runtime::current_thread()?;
    let handle = runtime.handle();

    runtime.block_on(async {
        let server = handle.scope();
        let request = server.child();

        let dropped = Arc::new(AtomicBool::new(false));
        let guard = OnDrop(Arc::clone(&dropped));
        let in_request = request.spawn(async move {
            let _guard = guard;
            pending::<()>().await;
        });
        let in_server = server.spawn(pending::<()>());

        // Ending the request cancels its task and leaves the server's task running.
        request.cancel();
        assert!(in_request.await.expect_err("cancelled").is_cancelled());
        assert!(
            dropped.load(Ordering::SeqCst),
            "the cancelled task's future was dropped"
        );
        assert!(!in_server.is_finished());
        println!("the request scope's task was cancelled; the server scope's task still runs");

        // Dropping the server scope cancels what is left.
        drop(server);
        assert!(in_server.await.expect_err("cancelled").is_cancelled());
        println!("dropping the server scope cancelled its task");
        Ok(())
    })
}
