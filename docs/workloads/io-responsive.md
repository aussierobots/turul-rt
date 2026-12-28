# I/O responsive

**Experimental.** For requests and long-lived streams with little computation. It makes workers look at their sockets much more often: a turn ends after a few tasks, and a busy worker takes a bounded number of socket events at a time. The exact values are in [ADR-009](../adr/ADR-009-executor-scheduling-policy.md) (D12).

**Measure the default on your load first.** This profile has not been shown to be better than it in general.

```rust
#[turul_rt::main(profile = "io-responsive")]
async fn main() {
    // Your server.
}
```

With the builder, where a setting beside the profile overrides its value:

```rust
use turul_rt::Runtime;

fn main() -> std::io::Result<()> {
    let runtime = Runtime::builder()
        .profile("io-responsive")
        .worker_threads(4)
        .busy_events(64)
        .build()?;
    runtime.block_on(async {
        // Your server.
    });
    Ok(())
}
```

```bash
TURUL_RT_NATIVE_PROFILE=io-responsive cargo run -p example-workload-guides
```

## What was measured

**Provisional.** These results are from application loads whose streamed requests did not stream ([what happened](../plans/performance-investigation.md#defect-the-agent-loads-never-streamed-found-2026-12-28)). None of them, the advantages included, is established until it is confirmed on corrected loads.

- On the A2A-shaped load it was chosen for, it **did not qualify**: with the server held to four processors an equally tuned Tokio was ahead on send and poll latency, and with each worker pinned to one the two were closer. Events from held streams arrived sooner than on Tokio, timed from when they were due ([qualification](../../benchmarks/runtime-contract/traces/qualification/README.md)).
- Against Tokio at its own defaults, selected by name, it was not shown within limits on that load either.
- Selected by name, it narrowed the default's gap on that load without closing it ([named profiles](../../benchmarks/runtime-contract/traces/named-profiles/README.md)).
- On very small requests it **costs about 30% more CPU a request than the default**, from the rule by which its scheduler wakes another worker, not from its next-task slot ([measured apart](../../benchmarks/runtime-contract/traces/next-task/README.md)) ([tuned setting](../../benchmarks/runtime-contract/traces/tuned-echo/README.md)). The same settings were slower than the default, by up to half again, at most ways of passing messages between tasks.
- Its better results were on loads that mix short requests with computation and streams, which is not what its name says it is for. Treat the name as an intention still to be earned.

It starts no compute workers and sets no limit.

The HTTP side of this guide: [turul-http, io-responsive](https://github.com/aussierobots/turul-http/blob/main/docs/workloads/io-responsive.md).
