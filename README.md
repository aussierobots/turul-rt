# turul-rt

turul-rt holds the shared foundations for [turul-a2a](https://github.com/aussierobots/turul-a2a) and [turul-mcp-framework](https://github.com/aussierobots/turul-mcp-framework): one runtime contract, one transport contract, durable execution and host integration, kept separate.

| Foundation | Crates | Owns |
| --- | --- | --- |
| Runtime | `turul-rt`, `turul-rt-macros`, `turul-rt-native`, `turul-rt-tokio`, `turul-rt-wasm` | Runtime handles, scopes, execution classes, time, sync, cancellation |
| Transport | `turul-http`, `turul-sse`, in the `turul-http` repository | Request handler and HTTP client contracts, streaming bodies, SSE, host adapters |
| Durable execution | `turul-task` | Acceptance, dispatch, claims and fenced leases, recovery, distributed cancellation, authorisation |
| Host integration | `turul-lambda-runtime`, `turul-aws` | Lambda Runtime API, AWS SDK adapter, SQS and Lambda dispatchers |

The governing design is [ADR-001](docs/adr/ADR-001-shared-runtime-transport-durable-execution.md).

## Status

Pre-release, in development and research. Every ADR is Proposed and the maintainer accepts them; the crates are at 0.0.1 and nothing is published. Milestones follow ADR-001. The repository carries benchmark and study harnesses beside the crates (`benchmarks/`), and the studies' findings are in `docs/plans/`.

`turul-http` and `turul-sse` moved to their own repository on 2026-12-21, with their examples, harnesses and ADR-003. It builds against this workspace, and its gates, not these, run the HTTP and SSE suites against the runtime backends. The milestone rows below record what was done here.

| Milestone | State |
| --- | --- |
| Workspace scaffold | done, merged to `main` |
| M0 Baseline (`m0/baseline`) | exit criterion met: inventories and numbers recorded; open items in [`benchmarks/baseline/README.md`](benchmarks/baseline/README.md) (Lambda cold start and x86_64, Linux hosts; the dev-dependency graph is audited and a CI job enforces it) |
| M1 Runtime contract (`m1/runtime-contract`) | `turul-rt` contract with `current()`, `set_default()` and one task wrapper that every backend runs; `turul-rt-tokio` backend; a conformance suite on both tokio flavours; loom models of the cancellation token and the task record; property and differential tests; `#[turul_rt::test]` with a paused clock on the tokio backend; trybuild fixtures on native and wasm32; six examples under `examples/` that run in the gates; coverage per crate with `scripts/coverage.sh`; benchmarked against the tokio baseline on fig. Findings in [`docs/plans/runtime-contract.md`](docs/plans/runtime-contract.md). Two extra allocations per spawn on the tokio backend are accepted. No framework changes in M1 |
| M2 HTTP contract | built on the tokio backend: `turul-http`, `turul-sse` and the hyper adapter pass 27 transport checks on both backends and both flavours; ADR-003 awaits acceptance |
| M3 Native reference backend | `turul-rt-native` passes the runtime, executor-form, transport and stream suites and runs the examples; ADR-006 awaits acceptance; the A2A and MCP ports have not started |
| Proving (2026-12-20) | proving done: stress, 30-minute soaks, Miri, coverage, benchmarks, the safe-Rust policy and an ADR traceability audit; evidence and open decisions in [`docs/plans/status-2026-12.md`](docs/plans/status-2026-12.md) and [`docs/plans/adr-traceability.md`](docs/plans/adr-traceability.md) |
| Performance investigation (2026-12-20 and 2026-12-21) | causes of the native backend's spawn cost, connection-burst failures and per-event CPU measured on the scheduler, burst, timer and HTTP studies; the first-party executor ([`crates/turul-rt-executor`](crates/turul-rt-executor), safe Rust) is offered beside the reference as selectable candidates of `turul-rt-native` (`candidates` feature; the reference stays the default), and every candidate runs the same conformance and stress suites (`scripts/check-candidates.sh`), and the HTTP and SSE suites in the `turul-http` repository; the comparison with plain Tokio and the Turul tokio backend is [`docs/plans/candidate-matrix.md`](docs/plans/candidate-matrix.md), generated from the measurements; JSON-RPC workloads over `turul-rpc` on every runtime, and compile times, are [`docs/plans/rpc-integration.md`](docs/plans/rpc-integration.md), generated the same way; the cost of a message between tasks by channel and placement, and latency at equal offered loads, are [`docs/plans/message-cost-and-load.md`](docs/plans/message-cost-and-load.md), generated the same way; [ADR-009](docs/adr/ADR-009-executor-scheduling-policy.md) (Proposed) records the proposal and the rule that selects a default; findings in [`docs/plans/performance-investigation.md`](docs/plans/performance-investigation.md), the connection-burst investigation (now in the `turul-http` repository) and [`docs/plans/native-executor-design.md`](docs/plans/native-executor-design.md), the abstraction review in [`docs/plans/runtime-abstraction-review.md`](docs/plans/runtime-abstraction-review.md) and the builder and macro design in [`docs/plans/runtime-configuration-design.md`](docs/plans/runtime-configuration-design.md); open decisions P11 to P13 in [`docs/plans/decisions-for-nick.md`](docs/plans/decisions-for-nick.md) |

## License

MIT OR Apache-2.0
