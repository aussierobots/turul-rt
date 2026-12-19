# M0 baseline: benchmarks and inventories

ADR-001 milestone M0 (Baseline). Exit criterion: reproducible inventories and numbers recorded.
Findings live in [`docs/plans/m0-inventory.md`](../../docs/plans/m0-inventory.md) (M0a) and
[`docs/plans/m0-baselines.md`](../../docs/plans/m0-baselines.md) (M0b). The tables there are
generated from the TSV files in this directory by `render.py`; no figure is typed by hand.

## Status

| Step | Artifact | State |
| --- | --- | --- |
| M0a | Pin framework HEADs and clone them (`pin.sh`, `pins.tsv`) | done |
| M0a | Host and toolchain record (`env.sh`, `env.tsv`) | done |
| M0a | Classified tokio inventory (`inventory.sh`, `inventory-*.tsv`) | done, self-checked against grep |
| M0a | Dependency-audit reproduction (`depgraph.sh`, `depgraph-*.tsv`, `audit.tsv`) | done |
| M0a | Public-API tokio report (`public_api.sh`, `public-api-*.tsv`) | done |
| M0b | Tokio microbenchmarks, multi-thread and current-thread (`run_micro.sh`) | done (5 runs; findings in `docs/plans/m0-baselines.md`) |
| M0b | Framework workloads (A2A and MCP, multi-thread and current-thread) | not started |
| M0b | Lambda baseline via `cargo lambda` local emulator | not started |

## Open items

- **Lambda baseline uses the cargo-lambda local emulator, not RIE.** Docker is not used (instruction from the maintainer). Emulator timings are not the Lambda runtime's; any claim must say so.
- **Linux hosts:** not provided. Every result records the Apple M5 Max host in `env.tsv`; Linux runs stay open.
- **AWS:** no AWS resources are used. Any real deployment needs the maintainer's explicit go-ahead.
- **Dev-dependency graph:** not yet audited (ADR-001 "Dependency policy" puts dev-dependencies in a separate check).

## Reproduce

Run from the repository root. Each command re-creates its artifact.

| Artifact | Command | Notes |
| --- | --- | --- |
| Pins and clones | `benchmarks/m0/pin.sh > benchmarks/m0/pins.tsv` | Reads `~/turul-a2a`, `~/turul-mcp-framework`; writes only inside `.inputs/` |
| Host record | `benchmarks/m0/env.sh > benchmarks/m0/env.tsv` | |
| Inventory | `benchmarks/m0/inventory.sh` | Writes `inventory-raw.tsv`, `inventory-summary.tsv`; fails if the macro self-check disagrees with grep |
| Dependency audit | `benchmarks/m0/depgraph.sh` | `cargo tree --locked`, no build |
| Public-API report | `benchmarks/m0/public_api.sh` | Needs `cargo +nightly`; builds rustdoc JSON for 36 library crates |
| Microbenchmarks | `RUNS=5 benchmarks/m0/run_micro.sh` | Quiet machine; 5 independent processes per workload and flavour |
| Findings tables | `benchmarks/m0/render.py` | Rewrites the generated blocks in the two findings docs |

## Rules for this directory

- The framework repositories are read-only inputs. Nothing under `~/turul-a2a` or `~/turul-mcp-framework` is written, including `target/`.
- Builds and benchmarks use plain clones in `.inputs/` (git-ignored). No git worktrees.
- Each repo builds into its own target directory under `.inputs/target/`, not the shared `CARGO_TARGET_ROOT`.
- The MCP repository does not track `Cargo.lock`. `pin.sh` captures one into `locks/` on first run; every graph command runs with `--locked`.
- Where the inventory disagrees with ADR-001 or `docs/plans/adr-001-evidence.md`, the findings doc records the difference. ADR-001 is not edited.
- Harness crate `tokio-baseline/` is standalone (its own empty workspace) and is not a member of the turul-rt workspace.
