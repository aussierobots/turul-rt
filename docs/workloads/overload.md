# Overload

A server offered more than it can carry should refuse some of it early, and keep answering cancellation and status.

## Refuse before accepting

Reserve a place for a piece of work, then spawn the work holding it. When every place is taken the reservation fails at once, so the request can be turned away before anything is done for it. The place is free again once the work is destroyed, however it ends.

```rust
use turul_rt::prelude::*;

#[turul_rt::main(max_reserved_tasks = 2)]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let handle = RuntimeHandle::current();
    let first = handle.try_reserve()?;
    let second = handle.try_reserve()?;
    // The third is refused: answer "busy" instead of starting it.
    assert!(handle.try_reserve().is_err());

    handle.spawn(first.hold(async {})).await?;
    assert!(handle.try_reserve().is_ok());
    drop(second);
    Ok(())
}
```

A scope can have a limit of its own, for one tenant, agent or kind of work: `handle.scope().max_reserved_tasks(n)`.

```bash
TURUL_MAX_RESERVED_TASKS=64 cargo run -p example-workload-guides
```

With the builder: `Runtime::builder().max_reserved_tasks(64)`.

## What the limit does not cover

- **`spawn` is never counted or refused.** Only work that reserves is bounded, and wake-ups of accepted work are never dropped.
- A handler that computes without awaiting, in its connection's own task, never holds more places than there are workers. A limit bounds it only once the computing is spawned or waits.
- Name lookups have limits of their own (`max_dns_lookups`, `max_waiting_dns_lookups`). Connections, handlers and streams are [turul-http](https://github.com/aussierobots/turul-http)'s. Per-user and per-tool quotas belong to the application or framework.

No limit is set by default.

## What was measured past capacity

**Provisional.** These results are from application loads whose streamed requests did not stream ([what happened](../plans/performance-investigation.md#defect-the-agent-loads-never-streamed-found-2026-12-28)). None of them, the advantages included, is established until it is confirmed on corrected loads.

On an MCP-shaped load offered more than four processors could carry ([overload](../../benchmarks/runtime-contract/traces/overload/README.md)):

- Native was **behind Tokio** on control and cancellation latency in every arrangement.
- Admission lowered latency by refusing computing: fewer computing calls completed. Count what you refuse as well as what you answer.
- On both backends, a connection that sends again within a few milliseconds waits far longer than one left idle, longer on native ([why](../../benchmarks/runtime-contract/traces/busy-connection-waits/README.md)).

`Control` and compute workers ([mixed compute](mixed-compute.md)) are the other means; neither has been shown to make native match Tokio past capacity.

The HTTP side of this guide: [turul-http, overload](https://github.com/aussierobots/turul-http/blob/main/docs/workloads/overload.md).
