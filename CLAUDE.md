# CLAUDE.md

1. Don’t assume. Don’t hide confusion. Surface tradeoffs.
2. Minimum code that solves the problem. Nothing speculative.
3. Touch only what you must. Clean up only your own mess.
4. Define success criteria. Loop until verified.

This file provides guidance to Claude Code when working in this repository.

## Project overview

turul-rt holds the shared foundations for [turul-a2a](https://github.com/aussierobots/turul-a2a) and [turul-mcp-framework](https://github.com/aussierobots/turul-mcp-framework). Licensed under MIT OR Apache-2.0.

The governing design is [ADR-001](docs/adr/ADR-001-shared-runtime-transport-durable-execution.md). Read it before changing structure. Supporting material: [impact](docs/plans/adr-001-impact.md), [evidence](docs/plans/adr-001-evidence.md).

Four foundations, kept separate:

| Foundation | Crates | Owns |
| --- | --- | --- |
| Runtime | `turul-rt` (application facade), `turul-rt-core` (contract), `turul-rt-macros`, `turul-rt-native`, `turul-rt-executor`, `turul-rt-tokio`, `turul-rt-wasm` | Runtime handles, scopes, execution classes, time, sync, cancellation |
| Transport | `turul-http`, `turul-sse`, in the `turul-http` repository (`../turul-http`) | Request handler and HTTP client contracts, streaming bodies, SSE, host adapters |
| Durable execution | `turul-task` | Acceptance, dispatch, claims and fenced leases, recovery, distributed cancellation, authorisation |
| Host integration | `turul-lambda-runtime`, `turul-aws` | Lambda Runtime API, AWS SDK adapter, SQS and Lambda dispatchers |

## Status

Kept current as work lands; detail in [`README.md`](README.md#status) and [`benchmarks/baseline/README.md`](benchmarks/baseline/README.md).

- Workspace scaffold: done, merged to `main`. The repository is development and research: the ADRs are Proposed, versions are 0.0.1, and `main` takes ordinary merges of the work branches.
- M0 Baseline (`m0/baseline`): exit criterion met (inventories and numbers recorded). Open: Lambda cold start and x86_64 (need real Lambda, so the maintainer's go-ahead), Linux hosts. The dev-dependency graph is audited and a CI job enforces it (`benchmarks/baseline/devgraph.sh --check`). Lambda figures so far come from the cargo-lambda emulator, not RIE; Docker is not used.
- Order (maintainer): no framework work until `turul-rt-native` works. M1 is `turul-rt` and `turul-rt-tokio` only. M2 is `turul-http`, `turul-sse` and the hyper adapter, tested on tokio. M3 is `turul-rt-native` first, then native HTTP, then A2A, then MCP, each framework only after native passes conformance, the HTTP suites and the no-tokio checks on fig. Do not touch turul-a2a or turul-mcp-framework until the M3 report on the native backend is approved. Each ADR (ADR-002 runtime contract, ADR-003 HTTP contract) is approved by the maintainer before the next milestone builds on it. After `turul-rt` and `turul-http` are parked and before any framework migration comes a Linux ARM64 validation in a Lima VM (`docs/plans/roadmap.md`); it is deferred, and no VM is provisioned before then.
- M1 (`m1/runtime-contract`, merged to `main` 2026-12-21): `turul-rt` contract with `RuntimeHandle::current()` and one task wrapper that every backend runs, `turul-rt-tokio` backend and conformance suite on both flavours, loom models of the cancellation token and the task record, property and differential tests, `#[turul_rt::test]` with a paused clock on the tokio backend, trybuild fixtures, six examples under `examples/`, coverage per crate (`scripts/coverage.sh`), benchmarked against the M0 tokio baseline on fig (`benchmarks/runtime-contract/`, findings in [`docs/plans/runtime-contract.md`](docs/plans/runtime-contract.md), including deviations from ADR-001). Two extra allocations per spawn on tokio are accepted. The dev-dependency audit runs as a CI job.
- Contract round 2 (same branch): ADR-002 (runtime contract) and ADR-003 (HTTP contract) written as Proposed; `Backend::executor` gives one allocation per spawn behind the `executor` feature. Autonomy mandate: proceed through M2 (HTTP on tokio), native backend, proving, then park. ADRs are accepted by the maintainer at the end.
- M2 (same branch): `turul-http` and `turul-sse` built with the hyper 1 adapter (HTTP/1.1, no hyper-util, no h2) and tokio sockets in `turul_rt_tokio::net`; 13 transport conformance checks pass on both tokio flavours; five HTTP examples run. Open: the Opus review, then the HTTP/2, TLS and connection-cap questions in ADR-003.
- M3 part 1 (same branch): `turul-rt-native` on async-executor and async-io passes the conformance, executor-form task, transport and stream suites and runs the examples, with no tokio in its tree and 1.03 allocations per spawn; ADR-006 written as Proposed. Open: the cooperative budget (ADR-002 D10), soak, stress, Miri and benchmarks (Step 5), the status document (Step 6). turul-a2a and turul-mcp-framework are untouched.
- Proving (2026-12-20): done. 12 runtime checks, 3 stress checks and 27 HTTP checks pass on both backends and flavours; two clean 30-minute soaks (the first failed on host port exhaustion and was rerun with a paced harness); Miri, coverage, benchmarks and 18 gates recorded in `docs/plans/status-2026-12.md`; ADR requirements traced to tests in `docs/plans/adr-traceability.md`; all first-party code is safe Rust by workspace lint. A handler panic is answered 500 before the head, a handler gets a child of the shutdown token, the server has a connection cap (1,024 by default) and the SSE decoder is linear and bounded by default. A producer task that panics fails its body. Open for the maintainer: ADR acceptance, the cooperative budget, TLS, native spawn contention (1.64× the tokio backend on multi-thread), proposals P1 to P10. turul-a2a and turul-mcp-framework remain untouched.
- Performance investigation (2026-12-20 and 2026-12-21): causes measured where possible, no production change. The native backend's spawn cost with an outside spawner is mostly the executor's task registry (598 ns on `async-executor` directly, 116 ns on its static form, 788 ns on the native backend, 211 ns plain tokio, at six workers); a further cost in the scheduling path and the Turul layer's share are not separated, and a worker or several producers show larger gaps; timers alone are not a cause, yet open event streams cost native 1.3× to 1.9× tokio's CPU per event (one to eight workers); an idle native server fails connection bursts like tokio and like an independent Rust server, a busy one fails more. The first-party executor (`crates/turul-rt-executor`, safe Rust) exists beside the reference as selectable candidates of `turul-rt-native` (below); findings in `docs/plans/performance-investigation.md` and `connection-burst-investigation.md` (now in `../turul-http`); ADR-001 amendment proposed in `adr-001-amendment-proposal.md`. Abstraction review (2026-12-21, `docs/plans/runtime-abstraction-review.md`): with the executor borrowed the Turul layer's remaining cost is the runtime handle cloned into each task; eight extra virtual calls cost no measured time, so static dispatch is not worth its type parameter; tokio's 256-task local queue does not explain native's lead.
- Candidates (2026-12-21, on `main`): the native backend keeps the reference on `async-executor` as the default and offers the first-party executor as `borrowed`, `worker-local` (the runtime made current once for each worker), and each with stealable slots, behind the `candidates` feature and `TURUL_RT_NATIVE_CANDIDATE`. One conformance and stress run covers every candidate (`scripts/check-candidates.sh`; the HTTP and SSE runs are the script of the same name in `../turul-http`); `runtime_context.rs` and `two_runtimes.rs` cover nesting, migration, panic containment, shutdown and two backends in one process. The comparison against plain Tokio and the Turul tokio backend, with throughput, latency, tail, CPU and memory, is `docs/plans/candidate-matrix.md`, generated from the TSVs by `benchmarks/report/build_candidates.py`; no default is selected before the maintainer approves (ADR-009 D10). The builder, `#[turul_rt::main]` and a public `Scheduling` are designs in `docs/plans/runtime-configuration-design.md`. Adaptive placement (thread-per-core, connections owned by a worker) is not built.
- Extraction (2026-12-21): `turul-http`, `turul-sse`, their examples, the soak and concurrency harnesses, the listen control and ADR-003 moved to the `turul-http` repository, which depends on this one by path. The entries above that name them are history. Nothing here runs the HTTP or SSE suites: a change to a runtime backend or the executor is also checked there (`scripts/ci-gates.sh` and `scripts/check-candidates.sh` in `../turul-http`).
- Wake policy (2026-12-22): a message between two tasks on several workers costs several times what it does on one; the first-party candidates ask to wake an idle worker when a task is queued and again when it is taken, and how much of the cost those requests make is not yet in a committed report. `worker-local-watched` (a timer-based watcher in place of the wake for a lone task) is a candidate, not yet measured; its open question is the delay, up to two periods, for a task queued behind a long computation. A `counters` feature reports what a scheduler did. ADR-009 D10 now keeps a policy with a measured advantage of its own. The reference executor's drop race has a standalone reproduction and an unfiled issue in `docs/upstream/`.

## Hard rules

- `turul-rt-core`, `turul-rt-native` and `turul-rt-wasm` have no tokio dependency, direct or transitive. Only `turul-rt-tokio` may depend on the tokio runtime; the `turul-rt` facade reaches it only through that crate, under its `tokio` feature.
- No tokio type in any public API outside `turul-rt-tokio`.
- Outside backend crates, never call `std::time::Instant::now`, `SystemTime::now`, `chrono::Utc::now`, `tokio::spawn` or `std::thread::spawn` (enforced by `clippy.toml`).
- All first-party crates use safe Rust. `unsafe_code = "forbid"` sits in `[workspace.lints.rust]`, every member (crates, examples, benchmarks) has `[lints] workspace = true` and no lints of its own, and every crate root under `crates/` keeps `#![forbid(unsafe_code)]`; `scripts/check-lints.sh` enforces all three. An exception needs its own ADR: necessity, alternatives, safety invariants, verification (Miri, loom) and maintenance cost, with reproducible benchmarks for a performance exception. The M7 scheduler (ADR-009) is the only anticipated candidate. Dependencies may contain unsafe code; `scripts/audit-unsafe.sh` lists them.
- User-implemented traits use `MaybeSend`/`MaybeSync` (`Send` on native, absent on wasm32).
- MCP target is the stateless 2026-07-28 spec plus the tasks extension. The 2025-11-25 lane is not ported here.
- Reuse maintained crates for HTTP parsing, TLS and cryptography. Never write an HTTP parser, TLS or cryptography.

## Crates

Prefer a module. A new crate needs one of these, stated when it is proposed:

- a dependency direction that cannot exist within one crate (it would be a cycle);
- a procedural macro;
- a dependency or platform that builds must be able to leave out entirely, which a feature cannot ensure (the Tokio backend);
- a consumer that must not depend on the owning crate;
- examples, fixtures and harnesses, which are `publish = false` for good.

A crate is added with its first implementation: no placeholders, and no crate to reserve a name. A new crate says whether it is published, where it comes in the publishing order and who depends on it. The publishable set and what packaging still needs are in `docs/plans/publication-review.md`.

## Workspace conventions

Follow the standards of turul-a2a and turul-mcp-framework: `resolver = "3"` workspace with an explicit `members` list, crates under `crates/`, examples under `examples/`, shared metadata in `[workspace.package]`, every dependency declared once in `[workspace.dependencies]` and used as `{ workspace = true }`, crate manifests inheriting `*.workspace = true` fields, `LICENSE-MIT` and `LICENSE-APACHE`, `CHANGELOG.md`, `AGENTS.md` beside this file, gate scripts in `scripts/`, `.claude/agents/` tracked. Where the two frameworks differ, this repo takes:

- one workspace version while the crates release together before 1.0, switching to per-crate versions at `turul-rt` 1.0 (as turul-mcp-framework does);
- `rust-version = "1.94"` (turul-a2a);
- a committed `Cargo.lock` (turul-a2a), so `scripts/check-tokio.sh` runs on a reproducible graph;
- `homepage` left out until the maintainer supplies a URL.

Check those repos before inventing a convention.

Errors:

- Every library error type derives `Display` and `Error` with `thiserror` (`thiserror = "2.0"` in `[workspace.dependencies]`). No hand-written `Display` or `Error` impls.
- `anyhow` is not used anywhere: library crates, examples, tests or benchmark harnesses. `deny.toml` bans it. A binary or harness that returns an error uses a small `thiserror` enum or `Result<(), Box<dyn std::error::Error>>`.
- `JoinError::Panicked` keeps the panic payload, so a caller can inspect it or re-raise it with `std::panic::resume_unwind`.

## Comments and names

- A comment says what the code is or does, or why a non-obvious choice holds. It never says where the code came from. No ADR or milestone numbers, no step, ticket or session references, no "as in turul-a2a", no baseline or plan names in code, manifests, scripts or tests. Those references go stale, and the framework repos show the result. Provenance belongs in `docs/`, the ADRs, `CHANGELOG.md` and commit messages, where it is corrected in one place.
- A comment that restates the code adds nothing. Delete it.
- A name says what a thing is or does, not when or why it was made. No milestone, phase or step labels (`m0`, `m1`, `step1`) in crate, module, file, directory, type, function or test names.
- Documents under `docs/` and `README.md` files may cite ADRs by number: they are the record.

## Backends and selection

[ADR-013](docs/adr/ADR-013-runtime-facade-and-bootstrap.md) governs (Proposed). In short:

- `turul-rt` is the application facade and `turul-rt-core` the contract. Backends and libraries depend on core only; applications, examples and binaries on the facade.
- A feature makes a backend available and never chooses it. The application selects one for each runtime at bootstrap, with native the intended default and no precedence between features; no backend stands in for one that is absent.
- Public preludes are backend-independent and the same under every feature set.
- Scheduling is configured per backend. Design for any number of backends and policies.
- Consumers hold no selection logic: no `#[cfg]` on a backend, feature list or backend test in a binary or example. Only a harness that measures one backend's internals, or an example of one backend's own facility, names it.
- A macro expands only to paths of the crate that exports it.

## Dependencies

- Gate a dependency by the condition it is needed under, and no wider. A platform-only crate sits under a target condition (`web-time` on wasm32-unknown-unknown). A backend sits behind its own crate and a feature (tokio only through `turul-rt-tokio`, made available by an `rt-tokio` feature on the crates that offer it). A dependency is unconditional only when every build needs it. A backend is never on by default in a shared or protocol crate, this repository's included. The application-facing A2A and MCP crates are meant to default to the native backend once ADR-001's gate passes, and not before.
- `[workspace.dependencies]` declares each dependency once, with `default-features = false` and the features the workspace uses.

## ADRs

- Location: `docs/adr/ADR-nnn-short-title.md`, numbered from ADR-001, the same convention as turul-a2a and turul-mcp-framework. Index in `docs/adr/README.md`.
- MADR structure: status, context, decision drivers, considered options, decision outcome, consequences, confirmation.
- Accepted ADRs are not rewritten; a new ADR supersedes them. Planned follow-ons are ADR-002 to ADR-012 (listed in ADR-001).
- Reference framework ADRs as "A2A ADR-029" or "MCP ADR-041" to avoid clashing with this repo's numbers.

## Build and check

```bash
cargo build --workspace
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all -- --check
cargo check -p turul-rt-core -p turul-rt-fixtures -p turul-task --target wasm32-unknown-unknown
cargo check -p turul-rt-core -p turul-rt-fixtures -p turul-task --target wasm32-wasip2
cargo +1.94 check --workspace --locked   # minimum supported Rust version (the `rust-version` in Cargo.toml)
scripts/check-tokio.sh        # tokio rules: absent from the runtime crates, features only through turul-rt-tokio
scripts/check-loom.sh         # loom models of the cancellation token, the task record and the executor's idle-worker protocol
scripts/check-miri.sh         # Miri over the tests of turul-rt that need no sockets or threads (nightly with the miri component)
scripts/check-lints.sh        # safe-Rust policy: workspace lint, inherited by every member, forbid attribute in every crate root
scripts/audit-unsafe.sh       # unsafe code by package, first-party and dependencies separately (docs/plans/unsafe-audit.tsv)
scripts/check-independence.sh # crate independence from the resolved dependency trees
scripts/run-examples.sh       # runs every example under examples/
```

## Verification

Verify claims against code: this repo, turul-a2a, turul-mcp-framework and crate sources at locked versions. Say what was not verified rather than guessing. Use Australian English in docs.
