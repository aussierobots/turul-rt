# turul-rt-core

The runtime contract: handles, tasks, scopes, cancellation, time, channels and socket traits, with no Tokio dependency.

Depend on this crate to write a library that runs on whichever runtime its application starts, or to write a backend. An application depends on `turul-rt`, which re-exports it.

```rust
use turul_rt_core::prelude::*;

async fn double(n: u64) -> Result<u64, JoinError> {
    RuntimeHandle::current().spawn(async move { n * 2 }).await
}
```

Part of [turul-rt](https://github.com/aussierobots/turul-rt/blob/main/README.md). Design: [ADR-002](https://github.com/aussierobots/turul-rt/blob/main/docs/adr/ADR-002-runtime-contract.md). Pre-release; not published (`publish = false`).
