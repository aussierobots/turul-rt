# Runtime contract benchmarks

Times the turul-rt contract on the tokio backend and compares it with plain tokio, using the baseline harness in
[`../baseline/`](../baseline/README.md), measured in the same session. The findings are in
[`docs/plans/runtime-contract.md`](../../docs/plans/runtime-contract.md); the tables there are generated
from the TSV files in this directory. No figure is typed by hand.

## What runs

`harness/` is a workspace member (`turul-rt-contract-harness`). It runs one workload through `turul-rt` and
`turul-rt-tokio` and prints `workload`, `flavour`, `unit`, `value` lines. The workload bodies are
`turul_rt::conformance::{spawn_join, pingpong, mpsc_transfer, sleep_lateness, cancel_to_observe}`, the same
functions the conformance tests call, so what is timed is what is checked. Batch sizes, warm-up counts, units and
the output format match the baseline harness, so one analysis serves both.

| Workload | Through the contract |
| --- | --- |
| `runtime_init` | `Runtime::multi_thread` or `Runtime::current_thread` build time |
| `spawn_join` | `RuntimeHandle::spawn` and `JoinHandle` await |
| `wake_pingpong` | two `mpsc` channels of capacity 1 |
| `mpsc_throughput` | one producer, one consumer, capacity 1024 |
| `timer_accuracy` | `RuntimeHandle::sleep_until` |
| `cancel_latency` | `CancellationToken::cancel` to the observing task finishing |
| `idle_memory` | 10,000 tasks parked on `CancellationToken::cancelled()` |

`broadcast_fanout` is not run: the contract has no broadcast channel yet.

## Reproduce

Quiet machine assumed. From the repository root:

```bash
RUNS=5 WORKERS=6 benchmarks/runtime-contract/run_micro.sh   # both sample files, both summaries, comparison.tsv, env.tsv
benchmarks/runtime-contract/run_allocations.sh              # allocations.tsv; exact, so machine load does not matter
RUNS=7 benchmarks/runtime-contract/run_spawn_phases.sh      # spawn-phases.tsv; the regression benchmark below
python3 benchmarks/runtime-contract/render_tables.py        # rewrites the generated blocks in the findings document
```

| File | Content |
| --- | --- |
| `env.tsv` | Host and toolchain record, written by `benchmarks/baseline/env.sh` |
| `direct_spawn_join` (harness workload, native build only) | `spawn_join` on `async-executor` used directly: the floor the native backend's spawn cost is read against |
| `raw-samples.tsv`, `baseline-samples.tsv`, `native-samples.tsv`, `native-baseline-samples.tsv` | Every sample of the contract and of plain tokio: run, workload, flavour, unit, value. Written by the run scripts and not committed (git ignores them); the summaries and comparisons are |
| `summary.tsv`, `baseline-summary.tsv` | Median of per-run medians and p99, with 95% bootstrap intervals (`benchmarks/baseline/analyse_micro.py`) |
| `allocations.tsv` | Heap allocations and bytes per spawn and join: plain tokio, the contract, and the contract's own cost with a backend that drops every task (`crates/turul-rt-tokio/tests/allocations.rs`, counted with dhat) |
| `spawn-phases.tsv` | Spawn and join time per task on the multi-thread runtime, split into the spawning and the joining side, for plain tokio, plain tokio carrying the contract's two extra allocations, and the contract (`crates/turul-rt-tokio/tests/spawn_phases.rs`): run, series, spawn ns per task, join ns per task |
| `comparison.tsv` | Contract against plain tokio per series, with the ratio and whether the intervals overlap (`compare.py`) |

## Reading the comparison

`ratio` is the contract median over the baseline median. `intervals overlap` says whether the two 95% intervals
of the median overlap. When they do not, the difference is larger than the spread across the runs of each series.
Both harnesses run in every run, back to back for each series, alternating which goes first. With five runs the
intervals are the spread of five per-run medians, so they are coarse. The comparison does not
say whether a difference matters; no threshold is set. The differences between the two harnesses besides the
contract itself are listed in the findings document.

## Regression benchmark: spawn phases

`run_spawn_phases.sh` is the regression benchmark for the spawn path. Run it after any change to `RuntimeHandle::spawn`, the task wrapper in `crates/turul-rt/src/task.rs`, or a backend's `spawn`, on a quiet machine, and compare the median spawn time of the `contract` series with the committed runs in `spawn-phases.tsv`, whose minimum and maximum the findings document tabulates. A median above the committed maximum, or a join time that grows, needs an explanation before the change lands. The `plain tokio` series is the same run's control: if it moved by the same amount, the machine moved, not the code. The script is measured, not gated: no threshold is set in CI, because the figure depends on the host.
