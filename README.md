# turul-rt

[![CI](https://github.com/aussierobots/turul-rt/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/aussierobots/turul-rt/actions/workflows/ci.yml?query=branch%3Amain)
[![Clippy](https://github.com/aussierobots/turul-rt/actions/workflows/clippy.yml/badge.svg?branch=main)](https://github.com/aussierobots/turul-rt/actions/workflows/clippy.yml?query=branch%3Amain)
[![Miri](https://github.com/aussierobots/turul-rt/actions/workflows/miri.yml/badge.svg?branch=main)](https://github.com/aussierobots/turul-rt/actions/workflows/miri.yml?query=branch%3Amain)
[![Loom](https://github.com/aussierobots/turul-rt/actions/workflows/loom.yml/badge.svg?branch=main)](https://github.com/aussierobots/turul-rt/actions/workflows/loom.yml?query=branch%3Amain)
[![Safe Rust](https://github.com/aussierobots/turul-rt/actions/workflows/safety.yml/badge.svg?branch=main)](https://github.com/aussierobots/turul-rt/actions/workflows/safety.yml?query=branch%3Amain)
[![Coverage](https://img.shields.io/badge/dynamic/json?url=https%3A%2F%2Fapi.github.com%2Frepos%2Faussierobots%2Fturul-rt%2Fcommits%2Fmain%2Fstatus&query=%24.statuses%5B0%5D.description&label=coverage)](https://github.com/aussierobots/turul-rt/actions/workflows/coverage.yml?query=branch%3Amain)
[![MSRV](https://img.shields.io/badge/dynamic/toml?url=https%3A%2F%2Fraw.githubusercontent.com%2Faussierobots%2Fturul-rt%2Fmain%2FCargo.toml&query=%24.workspace.package.rust-version&label=MSRV)](Cargo.toml)
[![Licence](https://img.shields.io/badge/dynamic/toml?url=https%3A%2F%2Fraw.githubusercontent.com%2Faussierobots%2Fturul-rt%2Fmain%2FCargo.toml&query=%24.workspace.package.license&label=licence)](#license)
[![Development status: pre-release](https://img.shields.io/badge/dynamic/toml?url=https%3A%2F%2Fraw.githubusercontent.com%2Faussierobots%2Fturul-rt%2Fmain%2FCargo.toml&query=%24.workspace.package.version&label=pre-release)](#status)

The badges read `main`: each workflow badge links to its runs, **Safe Rust** is `scripts/check-lints.sh`, coverage is the line figure that the Coverage run records on the commit, with the detail in that run's summary, and the last three are read from `Cargo.toml`.

turul-rt holds the shared foundations for [turul-a2a](https://github.com/aussierobots/turul-a2a) and [turul-mcp-framework](https://github.com/aussierobots/turul-mcp-framework): one runtime contract, one transport contract, durable execution and host integration, kept separate.

| Foundation | Crates | Owns |
| --- | --- | --- |
| Runtime | `turul-rt` (application facade), `turul-rt-core` (contract), `turul-rt-macros`, `turul-rt-native`, `turul-rt-executor`, `turul-rt-tokio` | Runtime handles, scopes, time, sync, cancellation |
| Transport | `turul-http`, `turul-sse`, in the `turul-http` repository | Request handler and HTTP client contracts, streaming bodies, SSE, host adapters |

The governing design is [ADR-001](docs/adr/ADR-001-shared-runtime-transport-durable-execution.md); its milestones set the order of work. The crates and the path of a request are drawn in [`docs/architecture.md`](docs/architecture.md).

## Status

Pre-release research and development. Every ADR is Proposed, the crates are at 0.0.1 and nothing is published. `turul-a2a` and `turul-mcp-framework` do not use it yet.

HTTP and SSE live in [`turul-http`](https://github.com/aussierobots/turul-http), which builds against this workspace from a sibling directory. Its gates run the HTTP and SSE suites on both backends, and CI here runs them at the commit `ci/turul-http.rev` names.

| Area | State |
| --- | --- |
| Application facade (`turul-rt`) | `#[turul_rt::main]`, `Runtime::builder()`, sockets and the choice of backend at run time ([ADR-013](docs/adr/ADR-013-runtime-facade-and-bootstrap.md)) |
| Runtime contract (`turul-rt-core`) | `RuntimeHandle::current()`, one task wrapper for every backend, scopes, cancellation, time and channels; a conformance suite, loom models and property tests ([ADR-002](docs/adr/ADR-002-runtime-contract.md)) |
| Tokio backend (`turul-rt-tokio`) | both flavours; `#[turul_rt::test]` with a paused clock |
| Native backend (`turul-rt-native`) | on `async-executor` (the default) and `async-io`, with no Tokio in its tree ([ADR-006](docs/adr/ADR-006-native-reference-backend.md)) |
| Experimental schedulers | a first-party executor in safe Rust beside the default, behind the `candidates` feature; see below ([ADR-009](docs/adr/ADR-009-executor-scheduling-policy.md)) |
| WebAssembly, durable execution, Lambda, AWS | planned, no crate yet |

Known issue: the default native executor, `async-executor` 1.14.1, can leave a task unfinished for ever when another thread wakes it while the runtime is being dropped ([smol-rs/async-executor#167](https://github.com/smol-rs/async-executor/issues/167), [reproduction](docs/upstream/async-executor-drop-race/ISSUE.md)). Under the proposed rule for selecting a default (ADR-009 D10), that rules this executor out as the long-term one.

### Experimental schedulers

Chosen when a runtime starts, through `TURUL_RT_NATIVE_CANDIDATE`. None is selected. Each runs the same conformance and stress suites (`scripts/check-candidates.sh`).

| Candidate | What it does |
| --- | --- |
| `borrowed`, `worker-local` | a queue for each worker, with stealing; a task carries its runtime handle, or each worker makes the runtime current once |
| `borrowed-slots`, `worker-local-slots` | the same, with a next-task slot that any worker may steal from. |
| `worker-local-handoff` | a worker that takes a task wakes another only if it had slept and a task still waits |
| `worker-local-watched` | a task queued alone wakes nobody while an idle worker watches on a 1 ms timer; new, not yet measured |
| `worker-local-selective` | wakes another worker only while work is queued; a lone task that yields wakes nobody. New, not yet measured |
| `owned`, `owned-lending` | a task belongs to one worker; with lending, an idle worker takes from a backlog |

### Measurements and findings

All on one macOS aarch64 host unless a report says otherwise; no Linux measurements yet.

| Report | Subject |
| --- | --- |
| [`http-comparison.md`](docs/plans/http-comparison.md) | the current HTTP comparison with Tokio: throughput, latency at equal load, system calls |
| [`scheduler-results.md`](docs/plans/scheduler-results.md) | every candidate against plain Tokio and the Tokio backend: spawn, messaging and tails; wake-ups and idle CPU for six of the candidates; compile times |
| [`candidate-matrix.md`](docs/plans/candidate-matrix.md) | every candidate against plain Tokio and the Tokio backend: throughput, latency, tails, CPU, memory |
| [`message-cost-and-load.md`](docs/plans/message-cost-and-load.md) | cost of a message by channel and placement; latency at equal offered loads |
| [`rpc-integration.md`](docs/plans/rpc-integration.md) | JSON-RPC workloads over `turul-rpc`, and compile times |
| [`performance-investigation.md`](docs/plans/performance-investigation.md), [`runtime-abstraction-review.md`](docs/plans/runtime-abstraction-review.md) | where the native backend's costs come from |
| [`runtime-contract.md`](docs/plans/runtime-contract.md), [`benchmarks/baseline/README.md`](benchmarks/baseline/README.md) | the contract against the Tokio baseline |
| [`status-2026-12.md`](docs/plans/status-2026-12.md), [`adr-traceability.md`](docs/plans/adr-traceability.md) | soaks, Miri, coverage; ADR requirements traced to tests |

Crates and publication: [`publication-review.md`](docs/plans/publication-review.md). Open decisions are in [`decisions-for-nick.md`](docs/plans/decisions-for-nick.md). Gates: `scripts/ci-gates.sh`.

## Using it

An application depends on `turul-rt`; a library or a backend on `turul-rt-core`.

```rust
use turul_rt::prelude::*;

#[turul_rt::main]
async fn main() {
    RuntimeHandle::current().spawn(async {}).await.ok();
}
```

A feature makes a backend available (`native`, on by default, and `tokio`); the program chooses one when it builds a runtime, and with none named it is Turul Native. Every example is an application like this and names no backend:

```bash
cargo run -p example-spawn-and-join
TURUL_BACKEND=tokio cargo run -p example-spawn-and-join --features turul-rt/tokio
```

`paused-clock-test` is the exception: it shows the Tokio backend's paused test clock.

## License

MIT OR Apache-2.0
