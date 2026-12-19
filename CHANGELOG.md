# Changelog

All notable changes to the `turul-rt` workspace are documented here.
This project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).
Format inspired by [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## [Unreleased]

### Added

- Workspace scaffold for ADR-001: ten crates under `crates/` with no dependencies yet, workspace metadata, `clippy.toml`, `deny.toml`, `scripts/check-tokio.sh`, `scripts/ci-gates.sh` and CI.
- `turul-rt` runtime contract: `RuntimeHandle` and the `Backend` trait, `TaskScope`, `CancellationToken`, `JoinHandle` and `JoinError`, monotonic and wall clocks, bounded `mpsc`, `MaybeSend` and `MaybeSync`. `turul_rt::conformance`, behind the `conformance` feature, holds the checks every backend must pass and the workloads the benchmark times.
- Task context: `RuntimeHandle::current()`, `try_current()`, `set_default()` and `enter()`. Every spawned task is run through one wrapper in `turul-rt` that installs its handle for each poll, catches panics and handles abort and shutdown, so these hold on any backend. A task and its `JoinHandle` share one allocation; spawn and join allocate three times against one for plain tokio.
- `JoinError` and `SendError` derive `Display` and `Error` with `thiserror`. `JoinError::Panicked` keeps the panic payload (`is_panic`, `is_cancelled`, `into_panic`).
- Aborting a task that has finished is a no-op, and awaiting it returns its output. `JoinHandle::is_finished`.
- Verification of the cancellation token: loom models (`scripts/check-loom.sh`, a gate), a property test against a plain model, and a differential test against tokio-util's token in `turul-rt-tokio`.
- `#[turul_rt::test(runtime = ..., start_paused, worker_threads = n)]` (feature `macros`) and the `turul_rt::testing::TestRuntime` trait it runs on. `turul-rt-tokio` implements it; its `test-util` feature adds the paused clock and `advance`.
- `turul-rt-tokio`: the tokio backend, with multi-thread and current-thread runtimes. The only crate that depends on tokio.
- `benchmarks/runtime-contract/`: the contract's microbenchmarks, compared with the plain-tokio baseline, and the allocation count per spawn, with the findings in `docs/plans/runtime-contract.md`.
- Repository rules in `CLAUDE.md` for comments and names, for gating dependencies and for errors (`thiserror`, no `anyhow`; `deny.toml` bans it).
- A gate for the minimum supported Rust version, 1.94, and a dev-dependency graph audit of both frameworks (`benchmarks/baseline/devgraph.sh`).

### Changed

- `scripts/check-tokio.sh` reads which crate enables each tokio feature, instead of excluding `turul-rt-tokio` by name.
- The M0 benchmarks and plans are named for what they are: `benchmarks/baseline/` and `docs/plans/baseline-*.md`.

The workspace stays at 0.0.1. Nothing is published or deployed, so there is no version to bump.
