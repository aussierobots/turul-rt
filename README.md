# turul-rt

turul-rt holds the shared foundations for [turul-a2a](https://github.com/aussierobots/turul-a2a) and [turul-mcp-framework](https://github.com/aussierobots/turul-mcp-framework): one runtime contract, one transport contract, durable execution and host integration, kept separate.

| Foundation | Crates | Owns |
| --- | --- | --- |
| Runtime | `turul-rt`, `turul-rt-macros`, `turul-rt-native`, `turul-rt-tokio`, `turul-rt-wasm` | Runtime handles, scopes, execution classes, time, sync, cancellation |
| Transport | `turul-http`, `turul-sse` | Request handler and HTTP client contracts, streaming bodies, SSE, host adapters |
| Durable execution | `turul-task` | Acceptance, dispatch, claims and fenced leases, recovery, distributed cancellation, authorisation |
| Host integration | `turul-lambda-runtime`, `turul-aws` | Lambda Runtime API, AWS SDK adapter, SQS and Lambda dispatchers |

The governing design is [ADR-001](docs/adr/ADR-001-shared-runtime-transport-durable-execution.md).

## Status

Pre-release, design stage. Milestones follow ADR-001.

| Milestone | State |
| --- | --- |
| Workspace scaffold (`bootstrap/workspace`) | done, committed locally, not pushed |
| M0 Baseline (`m0/baseline`) | exit criterion met: inventories and numbers recorded; open items in [`benchmarks/baseline/README.md`](benchmarks/baseline/README.md) (Lambda cold start and x86_64, Linux hosts, and the CI job that enforces the dev-dependency graph, which is audited) |
| M1 Runtime contract, first half (`m1/runtime-contract`) | `turul-rt` contract with `current()`, `set_default()` and one task wrapper that every backend runs; `turul-rt-tokio` backend; a conformance suite; loom, property and differential tests of the cancellation token; `#[turul_rt::test]` with a paused clock on the tokio backend; benchmarked against the tokio baseline on fig. Findings in [`docs/plans/runtime-contract.md`](docs/plans/runtime-contract.md). The per-spawn allocation target is not met (three against one) and needs a decision. Not started: the framework ports (need the maintainer's go-ahead), the native and wasm backends |
| M2 onwards | not started |

## License

MIT OR Apache-2.0
