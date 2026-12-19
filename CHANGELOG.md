# Changelog

All notable changes to the `turul-rt` workspace are documented here.
This project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).
Format inspired by [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## [Unreleased]

### Added

- Workspace scaffold for ADR-001: ten crates under `crates/` with no dependencies yet, workspace metadata, `clippy.toml`, `deny.toml`, `scripts/check-tokio.sh`, `scripts/ci-gates.sh` and CI.
- `turul-rt` runtime contract: `RuntimeHandle` and the `Backend` trait, `TaskScope`, `CancellationToken`, `JoinHandle` and `JoinError`, monotonic and wall clocks, bounded `mpsc`, `MaybeSend` and `MaybeSync`. `turul_rt::conformance` holds the checks every backend must pass and the workloads the benchmark times.
- `turul-rt-tokio`: the tokio backend, with multi-thread and current-thread runtimes. The only crate that depends on tokio.
- `benchmarks/runtime-contract/`: the contract's microbenchmarks, compared with the plain-tokio baseline, with the findings in `docs/plans/runtime-contract.md`.
- Repository rules in `CLAUDE.md` for comments and names, and for gating dependencies.

### Changed

- `scripts/check-tokio.sh` reads which crate enables each tokio feature, instead of excluding `turul-rt-tokio` by name.

The workspace stays at 0.0.1. Nothing is published or deployed, so there is no version to bump.
