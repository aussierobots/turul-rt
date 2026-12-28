# The general default

Start here. It is what you get by setting nothing.

```rust
#[turul_rt::main]
async fn main() {
    // Your server.
}
```

The native backend starts a worker for each processor. What the default scheduler and its settings are is in [ADR-009](../adr/ADR-009-executor-scheduling-policy.md) (D10); it may change while the crates are unpublished.

## `balanced`

`balanced` is the default under a name. Its use is to pin it: named in code, no `TURUL_RT_NATIVE_…` variable changes the runtime.

```rust
use turul_rt::Runtime;

fn main() -> std::io::Result<()> {
    let runtime = Runtime::builder().worker_threads(4).profile("balanced").build()?;
    runtime.block_on(async {
        // Your server.
    });
    Ok(())
}
```

```bash
TURUL_RT_NATIVE_PROFILE=balanced cargo run -p example-workload-guides
```

It follows the default if the default changes: it pins against the environment, not against a new release.

## What was measured

**Provisional.** These results are from application loads whose streamed requests did not stream ([what happened](../plans/performance-investigation.md#defect-the-agent-loads-never-streamed-found-2026-12-28)). None of them, the advantages included, is established until it is confirmed on corrected loads.

Against Tokio with its own defaults, on Linux:

- Short requests beside long computing calls, within capacity: native's defaults were well ahead on the latency of control requests.
- Short requests alone, over many connections and held-open streams: native was behind on request latency in most cases and used 2 to 3% more CPU a request. Events from held streams arrived sooner, timed from when they were due.
- Both kinds together: well ahead on control latency, behind on some medians.
- Past the rate the server can carry: behind on control and cancellation.

Details and revisions: [qualification](../../benchmarks/runtime-contract/traces/qualification/README.md), [overload](../../benchmarks/runtime-contract/traces/overload/README.md) and [the profiles selected by name](../../benchmarks/runtime-contract/traces/named-profiles/README.md).

## When to look further

- Handlers that compute for milliseconds beside requests that must answer quickly: [mixed compute](mixed-compute.md).
- Many short requests or streams, and you have measured a latency problem: [I/O responsive](io-responsive.md).
- More offered than the server can carry: [overload](overload.md).

The HTTP side of this guide: [turul-http, balanced](https://github.com/aussierobots/turul-http/blob/main/docs/workloads/balanced.md).
