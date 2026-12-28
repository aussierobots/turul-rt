# Streaming

A long-lived stream is usually one task that waits for something to happen and writes it out. HTTP, server-sent events and their limits are [turul-http](https://github.com/aussierobots/turul-http)'s; this is the runtime's part.

- **Own the task.** Spawn it on the request's or agent's scope, so it ends when they do ([cancellation](cancellation.md)).
- **Bound the channel.** `mpsc::channel(n)` makes a producer wait when the reader is `n` events behind, so a slow reader cannot grow memory without limit. It is the only channel so far.
- **Time from when an event is due.** Sleep until a deadline, not for a duration, so lateness does not add up.

```rust
use turul_rt::prelude::*;

#[turul_rt::main]
async fn main() {
    let handle = RuntimeHandle::current();
    let stream = handle.scope();
    let (events, mut sent) = mpsc::channel(8);

    let clock = handle.clone();
    stream.spawn(async move {
        let mut due = clock.now();
        for number in 0..3 {
            due += Duration::from_millis(5);
            clock.sleep_until(due).await;
            // Waits while the reader is eight events behind; fails once the reader is gone.
            if events.send(number).await.is_err() {
                return;
            }
        }
    });

    let mut received = Vec::new();
    while let Some(number) = sent.recv().await {
        received.push(number);
    }
    assert_eq!(received, [0, 1, 2]);
}
```

## Settings

Start with the [default](balanced.md). If events leave late because the workers are busy, try [`io-responsive`](io-responsive.md):

```bash
TURUL_RT_NATIVE_PROFILE=io-responsive cargo run -p example-workload-guides
```

## What was measured

**Provisional.** These results are from application loads whose streamed requests did not stream ([what happened](../plans/performance-investigation.md#defect-the-agent-loads-never-streamed-found-2026-12-28)). None of them, the advantages included, is established until it is confirmed on corrected loads.

Timed from when each event was due, native delivered held-stream events sooner than an equally tuned Tokio on the A2A-shaped load ([qualification](../../benchmarks/runtime-contract/traces/qualification/README.md)). Timed from when the server created the event, some mixed-load measurements were behind ([turul-http's performance report](https://github.com/aussierobots/turul-http/blob/main/docs/plans/performance.md)). Which matters depends on whether your events follow a clock or are produced by other work.

The HTTP side of this guide: [turul-http, streaming](https://github.com/aussierobots/turul-http/blob/main/docs/workloads/streaming.md).
