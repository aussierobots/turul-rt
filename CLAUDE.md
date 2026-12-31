# CLAUDE.md

1. Don’t assume. Don’t hide confusion. Surface tradeoffs.
2. Minimum code that solves the problem. Nothing speculative.
3. Touch only what you must. Clean up only your own mess.
4. Define success criteria. Loop until verified.

This file provides guidance to Claude Code when working in this repository.

## Project overview

turul-rt holds the shared foundations for [turul-a2a](https://github.com/aussierobots/turul-a2a) and [turul-mcp-framework](https://github.com/aussierobots/turul-mcp-framework). Licensed under MIT OR Apache-2.0.

The governing design is [ADR-001](docs/adr/ADR-001-shared-runtime-transport-durable-execution.md). Read it before changing structure. Supporting material: [impact](docs/plans/adr-001-impact.md), [evidence](docs/plans/adr-001-evidence.md).

Four foundations, kept separate; durable execution and host integration have no crate until their first implementation:

| Foundation | Crates | Owns |
| --- | --- | --- |
| Runtime | `turul-rt` (application facade), `turul-rt-core` (contract), `turul-rt-macros`, `turul-rt-native`, `turul-rt-executor`, `turul-rt-tokio`, `turul-rt-wasm` | Runtime handles, scopes, time, sync, cancellation |
| Transport | `turul-http`, `turul-sse`, in the `turul-http` repository (`../turul-http`) | Request handler and HTTP client contracts, streaming bodies, SSE, host adapters |

## Status

Research and development: ADR-002, ADR-006, ADR-013 and ADR-014 Accepted and the other ADRs Proposed, version 0.0.1, nothing published. The current work is performance, not parking: to beat an equally tuned Tokio on representative A2A and MCP workloads with correctness intact, judged at fixed offered rates by the criteria in ADR-001 (Confirmation), through policies configured for each workload. Three comparisons are mandatory and reported apart, each with CPU, p50, p99, cancellation and streaming: native's default against Tokio's defaults, a native profile against Tokio's defaults, and tuned native against equally tuned stable Tokio, which is the engineering qualification; experimental Tokio is a separate control. Throughput capacity gets one bounded measurement on the Linux machine, the load generator on CPUs of its own; a fuller one waits for a second machine. Optimise measured HTTP, streaming and cancellation bottlenecks; no further runtime-only optimisation without evidence that it helps an application. Alternative reactor and timer designs may be built where measurements justify them, in safe Rust. Application results before workload version 4 are historical: their streamed requests did not stream, or were timed or mixed differently. On version 4 (2026-12-30, 8 s windows, `traces/three-comparisons/`) native is far ahead of Tokio's defaults on the computing loads within capacity, ahead of tuned Tokio only in part, and behind on `a2a-live`; in an overload burst `mixed-compute` takes seconds unless computing is classed onto compute workers, which does as a Tokio compute pool does, equal latency not established (`traces/classification/`); **The repository is parked (maintainer, 2026-12-31): performance qualification is not met and production readiness is not established.** The next phase is framework integration and validation. A row of a campaign carries its evidence (ADR-001, Confirmation). A campaign declares its arms before it runs, and a comparison is scored only under the scorer's current rules. What is open before a later parking review is in [`park-review.md`](docs/plans/park-review.md); history is in git and `CHANGELOG.md`. Keep this section to the current state.

- Framework integration (maintainer): `turul-a2a` and `turul-mcp-framework` sessions integrate experimentally once their Tokio baselines are recorded, by `docs/plans/framework-migration.md`; this repository's sessions never edit them. Nothing is published, and no production default changes before qualification and the Linux ARM64 validation. Performance is now measured on a bare-metal Linux x86_64 machine, with no further speculative macOS optimisation until its results are in. A Linux ARM64 validation in a Lima VM follows parking and precedes any framework migration (`docs/plans/roadmap.md`); no VM before then.
- The native backend's development default is `worker-local-handoff` with turns of a millisecond, admission from the shared queue, steals of up to half a queue and the `mio-few` driver (ADR-009 D10). Scheduler, driver and turn settings are experimental builder options; the reference on `async-executor` is the comparison baseline and not eligible as a final default (a known task-losing defect). `worker-local-watched` and `worker-local-handoff` lead and `worker-local` is the baseline. No final default is selected before the maintainer approves, and nothing is removed because a default is selected.
- HTTP and SSE live in `../turul-http`, which depends on this repository by path. Nothing here runs their suites: a change to a runtime backend or the executor is also checked there.

## Hard rules

- `turul-rt-core`, `turul-rt-native` and any wasm backend have no tokio dependency, direct or transitive (what `js-sys` declares for an Emscripten build with an unstable `cfg`, which nothing here makes, is not one). Only `turul-rt-tokio` may depend on the tokio runtime; the `turul-rt` facade reaches it only through that crate, under its `tokio` feature.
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

A crate is added with its first implementation: no placeholders, and no crate to reserve a name. A new crate says whether it is published, where it comes in the publishing order and who depends on it. The publishable set and what publication still needs are in ADR-013 D12.

## Workspace conventions

Follow the standards of turul-a2a and turul-mcp-framework: `resolver = "3"` workspace with an explicit `members` list, crates under `crates/`, examples under `examples/`, shared metadata in `[workspace.package]`, every dependency declared once in `[workspace.dependencies]` and used as `{ workspace = true }`, crate manifests inheriting `*.workspace = true` fields, `LICENSE-MIT` and `LICENSE-APACHE`, `CHANGELOG.md`, `AGENTS.md` beside this file, gate scripts in `scripts/`, `.claude/agents/` tracked. Where the two frameworks differ, this repo takes:

- one workspace version while the crates release together before 1.0, switching to per-crate versions at `turul-rt` 1.0 (as turul-mcp-framework does);
- `rust-version = "1.94"` (turul-a2a);
- a committed `Cargo.lock` (turul-a2a), so `scripts/check-tokio.sh` runs on a reproducible graph;
- `homepage` left out until the maintainer supplies a URL.

Check those repos before inventing a convention.

Errors:

- Every library error type derives `Display` and `Error` with `thiserror` (`thiserror = "2.0"` in `[workspace.dependencies]`). No hand-written `Display` or `Error` impls.
- `anyhow` is not used anywhere: library crates, examples, tests or benchmark harnesses. `deny.toml` bans it, and lets it through only as a dependency of `wstd`, which requires it. A binary or harness that returns an error uses a small `thiserror` enum or `Result<(), Box<dyn std::error::Error>>`.
- `JoinError::Panicked` keeps the panic payload, so a caller can inspect it or re-raise it with `std::panic::resume_unwind`.

## Comments and names

- A comment says what the code is or does, or why a non-obvious choice holds. It never says where the code came from. No ADR or milestone numbers, no step, ticket or session references, no "as in turul-a2a", no baseline or plan names in code, manifests, scripts or tests. Those references go stale, and the framework repos show the result. Provenance belongs in `docs/`, the ADRs, `CHANGELOG.md` and commit messages, where it is corrected in one place.
- A comment that restates the code adds nothing. Delete it.
- A name says what a thing is or does, not when or why it was made. No milestone, phase or step labels (`m0`, `m1`, `step1`) in crate, module, file, directory, type, function or test names.
- Documents under `docs/` and `README.md` files may cite ADRs by number: they are the record.

## Backends and selection

[ADR-013](docs/adr/ADR-013-runtime-facade-and-bootstrap.md) governs (Accepted). In short:

- `turul-rt` is the application facade and `turul-rt-core` the contract. Backends and libraries depend on core only; applications, examples and binaries on the facade.
- A feature makes a backend available and never chooses it. The application selects one for each runtime at bootstrap, with native the intended default and no precedence between features; no backend stands in for one that is absent.
- On `wasm32` the host's event loop is the only backend and no feature chooses it; the facade's build script decides which backends a target has.
- Public preludes are backend-independent and the same under every feature set.
- Scheduling is configured per backend. Design for any number of backends and policies.
- One `main` branch carries the policies. An experimental implementation is merged behind a setting that is off unless chosen, inside the existing executor or backend, never as a copy. A disappointing result under one configuration does not remove it; only a correctness failure that cannot be fixed, or the maintainer, does (ADR-009 D10).
- A native setting an application may choose is reachable alike through `native::Options`, the builder, `#[turul_rt::main]` and a variable. Adding or changing one updates [`policy-inventory.md`](docs/plans/policy-inventory.md) with what was measured and what tests it.
- A profile is named for what an application is for and never numbered. While unpublished, a name's settings follow the evidence and a test holds them; a measurement is recorded by its individual settings, never by a profile name alone (ADR-009 D12).
- Consumers hold no selection logic: no `#[cfg]` on a backend, feature list or backend test in a binary or example. Only a harness that measures one backend's internals, or an example of one backend's own facility, names it.
- A macro expands only to paths of the crate that exports it.
- Consumers never name a task class for each operation: an unnamed spawn is `User`, frameworks classify at dispatch with application and registration overrides, and scheduling knows no protocol (ADR-002 D9).
- Work is turned away before it is accepted, never after: reserve a place (`try_reserve`) and spawn `hold` of the work. `spawn` and wake-ups are never counted or refused (ADR-002 D11).
- `TaskClass` is scheduling only. Execution environments (sandboxed tools, accelerators, remote) and resource requirements are not classes, and have no API until first implemented (ADR-001).

## Dependencies

- Gate a dependency by the condition it is needed under, and no wider. A platform-only crate sits under a target condition (`web-time` on wasm32-unknown-unknown). A backend sits behind its own crate and a feature (tokio only through `turul-rt-tokio`, made available by a feature on the crates that offer it, `tokio` on the facade). A dependency is unconditional only when every build needs it. A backend is never on by default in a shared or protocol crate, this repository's included; the application facade, `turul-rt`, defaults to native. The application-facing A2A and MCP crates are meant to default to the native backend once ADR-001's gate passes, and not before.
- `[workspace.dependencies]` declares each dependency once, with `default-features = false` and the features the workspace uses.

## ADRs

- Location: `docs/adr/ADR-nnn-short-title.md`, numbered from ADR-001, the same convention as turul-a2a and turul-mcp-framework. Index in `docs/adr/README.md`.
- MADR structure: status, context, decision drivers, considered options, decision outcome, consequences, confirmation.
- Accepted ADRs are not rewritten; a new ADR supersedes them. Planned follow-ons are ADR-002 to ADR-012 (listed in ADR-001).
- Reference framework ADRs as "A2A ADR-029" or "MCP ADR-041" to avoid clashing with this repo's numbers.

## Documentation

A document changes in the same commit as what it describes, not in a later tidy-up. Each subject has one owner, listed in [`docs/README.md`](docs/README.md), and a superseded document is deleted, links to it included.

- State lives in `docs/plans/park-review.md`, open decisions in the ADRs, history in git and `CHANGELOG.md`.
- The root `README.md` carries no figures, scheduler names or list of reports.
- A report names the revision it measured and never calls itself current; a rerun replaces it.
- Before deleting or renaming a file, `git grep` its name and fix every hit in the same commit.

## Verification

| When | Run |
| --- | --- |
| While working | `cargo test`/`clippy -p <package>`; a loom model or Miri when concurrency or ownership changed |
| Before a push | `scripts/verify.sh` (what the change can affect); hosted CI then runs every gate on Linux, so do not repeat the full set here |
| Integration milestones (a contract, crate set or layout another repository pins) and before parking | `scripts/ci-gates.sh`, with `FRESH=1` before parking |

A check that has passed on the same code, tools and settings is not run again; a failure drops its record. A change to a dependency of the contract or the executor runs every loom model and Miri. Nothing required before parking is waived.

```bash
cargo build --workspace
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all -- --check
cargo check -p turul-rt-core -p turul-rt-fixtures --target wasm32-unknown-unknown
cargo check -p turul-rt-core -p turul-rt-fixtures --target wasm32-wasip2
cargo +1.94 check --workspace --locked   # minimum supported Rust version (the `rust-version` in Cargo.toml)
scripts/check-tokio.sh        # tokio rules: absent from the runtime crates, features only through turul-rt-tokio
scripts/check-loom.sh         # loom models of the cancellation token, the task record and the executor's idle-worker protocol
scripts/check-miri.sh         # Miri over the tests of turul-rt that need no sockets or threads (nightly with the miri component)
scripts/check-lints.sh        # safe-Rust policy: workspace lint, inherited by every member, forbid attribute in every crate root
scripts/audit-unsafe.sh       # unsafe code by package, first-party and dependencies separately (docs/plans/unsafe-audit.tsv)
scripts/check-independence.sh # crate independence from the resolved dependency trees
scripts/run-examples.sh       # runs every example under examples/
scripts/check-package.sh      # packages the publishable crates, tests them outside the workspace and builds an application on them
```

## Running tests

Use a Haiku agent for tests, gates and scripted runs where it can. It edits and commits nothing and reports exit codes and failing output verbatim; the caller judges failures and checks any figure that lands in git. Nothing else builds or tests during a measured run. A measured run has an owner, a machine and an expected end, said to any session sharing the machine. Past that end, look at the machine's processes and the result file, record the outcome and go on with the queued work: never wait on another session's message.

## Checking claims

Verify claims against code: this repo, turul-a2a, turul-mcp-framework and crate sources at locked versions. Say what was not verified rather than guessing. Use Australian English in docs.
