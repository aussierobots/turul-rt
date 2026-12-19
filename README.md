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
| M0 Baseline (`m0/baseline`) | exit criterion met: inventories and numbers recorded; open items in [`benchmarks/m0/README.md`](benchmarks/m0/README.md) (Lambda cold start and x86_64, Linux hosts, dev-dependency graph) |
| M1 onwards | not started; needs the maintainer's go-ahead |

## License

MIT OR Apache-2.0
