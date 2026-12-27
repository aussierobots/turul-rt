# Qualification of each workload

Each profile is judged on its own workload, stable Tokio tuned for that workload with as many candidates as native.
The candidates, the rule that picks one and the measures of the confirmation runs are written here before any run.

## Screen

Three rounds at the higher load on the Linux machine, four workers, server on four CPUs (unpinned), [`run.sh`](run.sh)
`screen`. Computing on workers of its own counts as an arrangement and is offered to both sides.

| Workload, profile | Native candidates | Stable Tokio candidates |
| --- | --- | --- |
| `mcp-long-60k`, `mixed-compute` | the `mixed-compute` preset; slots, `tasks:7`, 32 events; slots, `adaptive:50`; hand-off, `tasks:7`, 32 events; slots, `tasks:7`, 32 events, computing on 4 workers | defaults; every 7 tasks; every 7 tasks, computing on 4 workers; the same with 32 busy events; every 7 tasks, `block_in_place` |
| `a2a-live-100k`, `io-responsive` | default; slots, `tasks:7`, 32 events; hand-off, `tasks:7`, 32 events; slots, `tasks:7`; slots, `adaptive:50` | defaults; every 7 tasks; 32 busy events; every 7 tasks and 32 busy events; every 7 tasks, shared queue every 7 |

`block_in_place` is Tokio's usual arrangement for a handler that computes without yielding. It is a change to a scratch
copy of the RPC server ([`inplace.py`](inplace.py)), not part of `turul-http`.

**Rule, for each side alike** ([`select.py`](select.py)): leave out a candidate whose median CPU per request is more
than 3% above the side's lowest; of the rest take the lowest geometric mean, over every p50 and p99 of the workload's
operations, of its ratio to the side's defaults, or to the side's first candidate where defaults are not one.

## Confirmation

Fresh runs, ten rounds, the chosen setting of each side kept the same at both loads, four-CPU mask and then one worker
pinned to each CPU, the two judged apart. Loads: `mcp-long` at 30,000 and 60,000 requests a second, `a2a-live` and
`combined` at 50,000 and 100,000.

| Comparison | Servers | Workloads | Win measure, named beforehand |
| --- | --- | --- | --- |
| Out of the box | native default against Tokio default | all three, `combined` first | `control` p99 |
| `mixed-compute` | the chosen pair | `mcp-long` | `control` p99 |
| `io-responsive` | the chosen pair | `a2a-live` | `control` p99 |
| Research, reported apart | native's chosen `mixed-compute` against the chosen Tokio with the unstable eager driver hand-off | `mcp-long` | none |

Measures and limits are those of ADR-001 as [`score.py`](../../score.py) applies them: CPU per request within 1.03 times;
p50 and p99 of each operation, cancellation release and held-stream delivery from when due within 1.05 times; no error;
equal completed work. A profile qualifies where its comparison meets every limit and its win measure's whole interval is
5% better or more.

**Capacity**, bounded: each of those servers at rising offered rates, three rounds; the highest rate at which every
load is offered in full without failure, with the load generator's CPU use beside it. It is the capacity of this set-up,
load generator and server on one machine, not of a server.

## Screen result

2026-12-27, turul-rt 0000f6d, turul-http b87b0e7, three rounds: [`screen.tsv`](screen.tsv), [`screen.txt`](screen.txt).
No request failed. The rule chose:

| Workload | Native | Stable Tokio |
| --- | --- | --- |
| `mcp-long` | slots, `adaptive:50` | every 7 tasks, `block_in_place` (7 to 9 threads) |
| `a2a-live` | slots, `tasks:7`, 32 events | every 7 tasks |

Added before the confirmation runs: Tokio with computing on 4 workers, every 7 tasks and 32 busy events, as a second
Tokio arm on `mcp-long` and `combined`. It was close to the chosen one, and `block_in_place` cannot do well with pinned
workers, whose replacement threads keep the one CPU. Native has to meet the limits against both.

## Confirmation, four-CPU mask

2026-12-27, turul-rt a4c50e3, turul-http b87b0e7, ten rounds: [`confirm-mask.tsv`](confirm-mask.tsv), scored by
[`report.py`](report.py) into [`confirm-mask.txt`](confirm-mask.txt). No request failed. Counts are measures passing,
failing and inconclusive; `control` is native's p99 over Tokio's.

| Comparison | Workload | Counts | `control` p99 | Qualifies |
| --- | --- | --- | --- | --- |
| Out of the box | `mcp-long` 30k | 13/0/0 | 0.19 | yes |
| | `mcp-long` 60k | 12/0/1 | 0.16 | no, one inconclusive |
| | `a2a-live` 50k, 100k | 4/4/5, 4/6/3 | 1.37, 1.50 | no |
| | `combined` 50k, 100k | 14/4/3, 13/4/4 | 0.10, 0.19 | no, p50 limits failed |
| `mixed-compute` against `block_in_place` | `mcp-long` 30k, 60k | 8/2/3, 11/0/2 | 1.14, 0.63 | no |
| | `combined` 50k | 8/2/11 | 1.14 | no |
| | `combined` 100k | not scored | | no, unequal work in one round |
| `mixed-compute` against 4 compute workers | `mcp-long` 30k, 60k | 10/1/2, 10/1/2 | 0.70, 0.55 | no |
| | `combined` 50k, 100k | 13/1/7, 16/0/5 | 0.66, 0.59 | no |
| `io-responsive` | `a2a-live` 50k, 100k | 6/3/4, 4/5/4 | 1.32, 1.45 | no |

Held-stream delivery from when due is ahead on `a2a-live` in every comparison that has it.
