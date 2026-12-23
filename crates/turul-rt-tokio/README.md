# turul-rt-tokio

The Tokio backend for `turul-rt-core`, and the only crate of turul-rt that depends on the Tokio runtime.

An application gets it from `turul-rt` with the `tokio` feature. Depend on it directly for its paused test clock (feature `test-util`).

Part of [turul-rt](https://github.com/aussierobots/turul-rt/blob/main/README.md). Design: [ADR-002](https://github.com/aussierobots/turul-rt/blob/main/docs/adr/ADR-002-runtime-contract.md). Pre-release; not published (`publish = false`).
