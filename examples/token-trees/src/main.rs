//! Cancellation tokens form a tree. Cancelling a token cancels every token below it, even when the tokens in between
//! were dropped; cancelling a child leaves its parent alone.

use backend::Runtime;
use turul_rt::CancellationToken;
#[cfg(feature = "native")]
use turul_rt_native as backend;
#[cfg(not(feature = "native"))]
use turul_rt_tokio as backend;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let runtime = Runtime::current_thread()?;
    let handle = runtime.handle();

    runtime.block_on(async {
        let root = CancellationToken::new();
        let leaf = root.child_token().child_token();
        let sibling = root.child_token();

        // A task waits for the leaf to be cancelled.
        let waiter = {
            let leaf = leaf.clone();
            handle.spawn(async move {
                leaf.cancelled().await;
                "the leaf was cancelled"
            })
        };

        sibling.cancel();
        assert!(sibling.is_cancelled() && !root.is_cancelled() && !leaf.is_cancelled());
        println!("cancelling a child did not reach its parent or its cousin");

        // The tokens between the root and the leaf are gone; the cancel still arrives.
        root.cancel();
        println!("{}", waiter.await?);
        assert!(leaf.is_cancelled());

        // A token made below a cancelled one starts cancelled.
        assert!(root.child_token().is_cancelled());
        Ok(())
    })
}
