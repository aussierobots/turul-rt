# Baseline: benchmarks and inventories

ADR-001 milestone M0 (Baseline). Exit criterion: reproducible inventories and numbers recorded.
Findings live in [`docs/plans/baseline-inventory.md`](../../docs/plans/baseline-inventory.md) (M0a) and
[`docs/plans/baseline-benchmarks.md`](../../docs/plans/baseline-benchmarks.md) (M0b). The tables there are
generated from the TSV files in this directory by `render.py`; no figure is typed by hand.

## Status

| Step | Artifact | State |
| --- | --- | --- |
| M0a | Pin framework HEADs and clone them (`pin.sh`, `pins.tsv`) | done |
| M0a | Host and toolchain record (`env.sh`, `env.tsv`) | done |
| M0a | Classified tokio inventory (`inventory.sh`, `inventory-*.tsv`) | done, self-checked against grep |
| M0a | Dependency-audit reproduction (`depgraph.sh`, `depgraph-*.tsv`, `audit.tsv`) | done |
| M0a | Public-API tokio report (`public_api.sh`, `public-api-*.tsv`) | done |
| M0b | Tokio microbenchmarks, multi-thread and current-thread (`run_micro.sh`) | done (5 runs; findings in `docs/plans/baseline-benchmarks.md`) |
| M0b | Framework workloads (A2A and MCP, multi-thread and current-thread; `run_frameworks.sh`) | done (3 runs) |
| M0b | Lambda through `cargo lambda watch` emulator (`run_lambda.sh`); no Docker, not RIE, not real Lambda | done (3 runs), labelled "emulated on fig"; cold-start gate open; x86_64 not measured |
| M0 | Exit criterion (reproducible inventories and numbers recorded) | met, with the open items below |

## Open items

- **Lambda uses the cargo-lambda local emulator, not RIE.** Docker is not used (maintainer's instruction). All Lambda figures are labelled "emulated on fig" and are not Lambda's; cold start, init time and x86_64 are **not measured**, and ADR-001's Lambda gate stays open.
- **Host:** fig (macOS aarch64, M5 Max) is the first host, per ADR-001 Platforms. Every result records the host in `env.tsv`. Linux hosts are not provided; Linux runs stay open until the maintainer approves one.
- **AWS:** no AWS resources are used. Any real deployment needs the maintainer's explicit go-ahead.
- **Dev-dependency graph:** audited by `devgraph.sh` (`devgraph-sets.tsv`, `devgraph-packages.tsv`; findings in `docs/plans/baseline-inventory.md`). A CI job enforces it (`devgraph.sh --check`). The graph depends on the host, so each host has its own tables: the two named here are aarch64 macOS, the others carry the host triple. The MCP client's dev graph pulls a published turul-mcp-server 0.3.47.
- **A2A task cancel:** not measured (the echo agent has no cancellable task).

## Reproduce

Run from the repository root. Each command re-creates its artifact.

| Artifact | Command | Notes |
| --- | --- | --- |
| Pins and clones | `benchmarks/baseline/pin.sh > benchmarks/baseline/pins.tsv` | Reads `~/turul-a2a`, `~/turul-mcp-framework`; writes only inside `.inputs/` |
| Host record | `benchmarks/baseline/env.sh > benchmarks/baseline/env.tsv` | |
| Inventory | `benchmarks/baseline/inventory.sh` | Writes `inventory-raw.tsv`, `inventory-summary.tsv`; fails if the macro self-check disagrees with grep |
| Dependency audit | `benchmarks/baseline/depgraph.sh` | `cargo tree --locked`, no build |
| Dev-dependency audit | `benchmarks/baseline/devgraph.sh` | `cargo tree --locked` over normal and dev edges, no build; downloads crates the normal graph does not need |
| Public-API report | `benchmarks/baseline/public_api.sh` | Needs `cargo +nightly`; builds rustdoc JSON for 36 library crates |
| Microbenchmarks | `RUNS=5 benchmarks/baseline/run_micro.sh` | Quiet machine; 5 independent processes per workload and flavour |
| Framework workloads | `RUNS=3 benchmarks/baseline/run_frameworks.sh` | Builds the two examples in the clones; `oha` on this host; patches only `#[tokio::main]` in the clones and reverts |
| Lambda (emulator) | `RUNS=3 benchmarks/baseline/run_lambda.sh` | `cargo lambda watch`; no Docker |
| Evidence-doc recount | `benchmarks/baseline/evidence_check.sh` | Re-counts the `#[tokio::test]` figures in `adr-001-evidence.md` |
| Findings tables | `benchmarks/baseline/render.py` | Rewrites the generated blocks in the two findings docs |

## Rules for this directory

- The framework repositories are read-only inputs. Nothing under `~/turul-a2a` or `~/turul-mcp-framework` is written, including `target/`.
- Builds and benchmarks use plain clones in `.inputs/` (git-ignored). No git worktrees.
- Each repo builds into its own target directory under `.inputs/target/`, not the shared `CARGO_TARGET_ROOT`.
- The MCP repository does not track `Cargo.lock`. `pin.sh` captures one into `locks/` on first run; every graph command runs with `--locked`.
- Where the inventory disagrees with ADR-001 or `docs/plans/adr-001-evidence.md`, the findings doc records the difference. ADR-001 is not edited.
- Harness crate `tokio-baseline/` is standalone (its own empty workspace) and is not a member of the turul-rt workspace.
