//! Two producers feed one consumer through a bounded channel. A full channel makes a producer wait, and the channel
//! closes when the last sender is dropped.

use backend::Runtime;
use turul_rt::sync::mpsc;
#[cfg(feature = "native")]
use turul_rt_native as backend;
#[cfg(not(feature = "native"))]
use turul_rt_tokio as backend;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let runtime = Runtime::multi_thread(2)?;
    let handle = runtime.handle();

    runtime.block_on(async {
        let (tx, rx) = mpsc::channel::<u32>(2);

        let producers: Vec<_> = [0u32, 100]
            .into_iter()
            .map(|base| {
                let tx = tx.clone();
                handle.spawn(async move {
                    for i in 0..5 {
                        // Waits while two messages are already queued.
                        tx.send(base + i).await.expect("the consumer is alive");
                    }
                })
            })
            .collect();
        // The original sender is dropped here, so only the producers keep the channel open.
        drop(tx);

        let consumer = handle.spawn(async move {
            let mut received = Vec::new();
            while let Some(value) = rx.recv().await {
                received.push(value);
            }
            received
        });

        for producer in producers {
            producer.await?;
        }
        let mut received = consumer.await?;
        // Each producer's messages arrive in order; the two producers interleave.
        let low: Vec<_> = received.iter().copied().filter(|v| *v < 100).collect();
        assert_eq!(low, [0, 1, 2, 3, 4]);
        received.sort();
        println!("received {received:?}");
        assert_eq!(received.len(), 10);
        Ok(())
    })
}
