# CLAUDE.md

1. Don’t assume. Don’t hide confusion. Surface tradeoffs.
2. Minimum code that solves the problem. Nothing speculative.
3. Touch only what you must. Clean up only your own mess.
4. Define success criteria. Loop until verified.

The engineering rules for every coding agent. turul-rt holds the runtime contract and backends shared by [turul-a2a](https://github.com/aussierobots/turul-a2a) and [turul-mcp-framework](https://github.com/aussierobots/turul-mcp-framework); HTTP and SSE are in [turul-http](https://github.com/aussierobots/turul-http) (`../turul-http`), which builds these crates by path. Licensed MIT OR Apache-2.0. [ADR-001](docs/adr/ADR-001-shared-runtime-transport-durable-execution.md) is the governing design: read it before changing structure. Crate layout: [architecture](docs/architecture.md).

## State

Parked (maintainer, 2026-12-31): performance qualification is not met and production readiness is not established. Experimental framework integration is next, when the maintainer says. Linux ARM64 validation and qualification come before any production adoption. Nothing is published. Check by check: [park-review.md](docs/plans/park-review.md). What is ahead: [roadmap.md](docs/plans/roadmap.md).

## How work is done

- Before a change that is not trivial, state the objective, governing ADR, scope, acceptance criteria, verification and stop condition. Do not move the criteria to fit a result.
- Within the authorised scope, work without asking for confirmation, and stop when the objective is met. A new milestone or performance campaign, a new public API, subsystem or dependency, a default change and publication need the maintainer's word.
- Runtime, transport, framework protocols, execution environments and resource requirements stay separate.
- APIs are plain and readable, with configurable behaviour and safe defaults. No abstraction, option or dependency without a need.
- Experimental policies and settings are kept and configurable. Each has its purpose, evidence, limits and promotion criteria in the [policy inventory](docs/plans/policy-inventory.md); only the maintainer removes one.
- Report the level shown and no higher. S1 it builds. S2 it behaves, failures included. S3 dependency directions and public contracts hold. S4 it works in a real framework consumer. S5 production, performance and deployment gates pass.
- A critical change has positive and negative tests, and its regression test is seen to fail without the fix.
- Check dependency graphs and exported APIs separately: a clean `cargo tree` says nothing about a type in a signature.
- A result is PASS, FAIL, PARTIAL, INCONCLUSIVE, UNVERIFIED or DEFERRED (defined in park-review.md), with its command and revision. Missing evidence is never a pass.
- Performance: before reading a result, show equal completed work on equal resources over the same window, with thresholds set first; a campaign declares its arms and its rows carry their evidence (ADR-001, Confirmation). Report three comparisons apart: native defaults against Tokio defaults, a native profile against Tokio defaults, and tuned native against equally tuned stable Tokio, which native aims to beat. No optimisation without evidence that it helps an application.

## Hard rules

- `turul-rt-core`, `turul-rt-native` and any wasm backend have no tokio dependency, direct or transitive (what `js-sys` declares for an Emscripten build under an unstable `cfg`, which nothing here makes, is not one). Only `turul-rt-tokio` depends on the tokio runtime; the facade reaches it only through that crate, under its `tokio` feature.
- No tokio type in any public API outside `turul-rt-tokio`.
- Outside backend crates, never call `std::time::Instant::now`, `SystemTime::now`, `chrono::Utc::now`, `tokio::spawn` or `std::thread::spawn` (`clippy.toml`).
- Safe Rust only: `unsafe_code = "forbid"` in the workspace lints, every member inherits them and has no lints of its own, and every crate root under `crates/` has `#![forbid(unsafe_code)]`. An exception needs its own ADR (necessity, alternatives, safety invariants, Miri and loom, maintenance cost, benchmarks if for performance); the scheduler (ADR-009) is the only candidate expected. Dependencies may use unsafe code; `scripts/audit-unsafe.sh` lists them.
- User-implemented traits use `MaybeSend`/`MaybeSync`.
- The MCP target is the stateless 2026-07-28 specification with the tasks extension; 2025-11-25 is not ported here.
- HTTP parsing, TLS and cryptography come from maintained crates; never write them.
- The `reference` scheduler has a known race that loses a task: it stays behind `experimental-reference-scheduler` and is never a default.
- Never edit another repository, `turul-http` and the frameworks included.

## Backends and selection ([ADR-013](docs/adr/ADR-013-runtime-facade-and-bootstrap.md))

- Backends and libraries depend on `turul-rt-core`; applications, examples and binaries on the `turul-rt` facade.
- A feature makes a backend available and never chooses it. The application chooses for each runtime at bootstrap; native is the intended default, features have no precedence and no backend stands in for an absent one. On `wasm32` the host's event loop is the only backend. Scheduling is configured per backend; design for any number of backends and policies.
- Preludes name no backend and are the same under every feature set. Consumers hold no selection logic (`#[cfg]`, feature lists, backend tests); only a harness or example of one backend names it. A macro expands only to paths of the crate that exports it.
- A native setting is reachable through `native::Options`, the builder, `#[turul_rt::main]` and a variable; adding or changing one updates the policy inventory. Experimental policies sit inside the existing executor or backend, never as a copy, off unless chosen (ADR-009 D10).
- A profile is named for what it is for, never numbered; a test holds its settings, and a measurement records the settings, not the name (ADR-009 D12).
- Applications never name a task class for each operation: frameworks classify at dispatch with overrides, and scheduling knows no protocol (ADR-002 D9). `TaskClass` is scheduling only; execution environments and resource needs are not classes and have no API until built (ADR-001).
- Work is refused before it is accepted, never after: `try_reserve`, then spawn the held work. `spawn` and wake-ups are never counted or refused (ADR-002 D11).

## Crates and dependencies

- Prefer a module. A new crate needs one of: a dependency direction one crate cannot have; a procedural macro; a dependency or platform that builds must be able to leave out; a consumer that must not depend on the owner; or being an example, fixture or harness (`publish = false`). It arrives with its first implementation, never as a placeholder, and says whether it is published, in what order and who depends on it (ADR-013 D12).
- Gate a dependency by the condition that needs it and no wider: platform crates under target conditions, a backend in its own crate behind a feature. No shared or protocol crate turns a backend on by default; the facade defaults to native, and the A2A and MCP crates are to do so only after ADR-001's gate.
- Declare each dependency once in `[workspace.dependencies]`, with `default-features = false` and the features used.

## Conventions, ADRs and documents

- As turul-a2a and turul-mcp-framework (check them before inventing one): `resolver = "3"`, explicit members, `crates/` and `examples/`, inherited `[workspace.package]` metadata, `LICENSE-MIT`, `LICENSE-APACHE`, `CHANGELOG.md`, `AGENTS.md`, `scripts/`, tracked `.claude/agents/`. One workspace version until `turul-rt` 1.0, then per crate. `rust-version = "1.94"`. `Cargo.lock` is committed. No `homepage` until the maintainer gives one.
- Library errors derive with `thiserror`, never by hand. No `anyhow` anywhere (`deny.toml` lets it through only for `wstd`); binaries and harnesses use a small enum or `Box<dyn std::error::Error>`.
- A comment says what the code does or why; a name says what a thing is. No ADR or milestone numbers, sessions, baselines or "as in another repository" in code, manifests, scripts, tests or names.
- Australian English. Check claims against this repository, the frameworks and crate sources at locked versions, and say what was not verified.

- ADRs are `docs/adr/ADR-nnn-short-title.md` in MADR structure, indexed in `docs/adr/README.md`; follow-ons are listed in ADR-001. An Accepted ADR is not rewritten: an amendment the maintainer approves is recorded in its revision log, and a reversal is a new ADR. Write framework ADRs as "A2A ADR-029", "MCP ADR-041".
- Each subject has one owner ([docs/README.md](docs/README.md)) and the others link to it. A document changes in the commit that changes what it describes; a superseded one is deleted with its links (`git grep` before deleting or renaming).
- The root README has no figures, scheduler names or lists of reports. A report names the revision it measured and never calls itself current.

## Verification

| When | Run |
| --- | --- |
| While working | `cargo test` and `cargo clippy -p <package>`; a loom model or Miri when concurrency or ownership changed |
| Before a push | `scripts/verify.sh` (what the change can affect); hosted CI then runs every gate on Linux |
| A change to a backend or the executor | also `scripts/check-turul-http.sh`, `turul-http`'s gates at `ci/turul-http.rev`, as CI does |
| A contract, crate set or layout another repository pins, and before parking | `scripts/ci-gates.sh`, with `FRESH=1` before parking |

```bash
cargo build --workspace
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings && cargo fmt --all -- --check
cargo check -p turul-rt-core -p turul-rt-fixtures --target wasm32-unknown-unknown --target wasm32-wasip2
cargo +1.94 check --workspace --locked   # minimum supported Rust version
scripts/check-tokio.sh         # no tokio in the runtime crates
scripts/check-independence.sh  # crate independence, from resolved trees
scripts/check-lints.sh         # the safe-Rust policy
scripts/check-loom.sh          # loom models
scripts/check-miri.sh          # Miri (nightly with the miri component)
scripts/run-examples.sh        # every example
scripts/check-package.sh       # packaged crates, tested outside the workspace
scripts/audit-unsafe.sh        # unsafe code by package
```

A check that passed on the same code, tools and settings is not run again. A change to a dependency of the contract or the executor runs every loom model and Miri. Nothing required before parking is waived. A push is done when its hosted runs are green. Give gates and scripted runs to a Haiku agent where possible: it edits nothing and reports exit codes and failing output, and the caller judges them. Nothing else builds or tests during a measured run, which has a stated owner, machine and expected end; past that end, check the machine and the results and carry on rather than wait for a message.
