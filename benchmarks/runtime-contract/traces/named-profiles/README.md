# The named profiles against tuned Tokio

> **Stream and progress figures from the agent loads are withdrawn** (2026-12-28). The `stream` load (`a2a`,
> `a2a-live`, `combined`) and the `progress` load (`mcp-long`, `combined`) called a method that does not stream, and
> measured a one-event error reply counted as a success. Held events (`live`, `ticks`) and the runtime's own harness are
> not affected. **Everything else from these loads is provisional**, advantages included, until confirmed on corrected
> ones: arms were given the same requests, but of a load without that streaming work
> ([detail](../../../../docs/plans/performance-investigation.md)).

Native selected as an application selects it, by profile name and nothing else, against the stable Tokio arrangements
that the [qualification](../qualification/README.md) screen chose for each workload. Written before any run.

Ten rounds of fresh runs on the Linux machine, four workers, server on four CPUs (unpinned), [`run.sh`](run.sh).
Pinned workers are not run. Loads: `mcp-long` at 30,000 and 60,000 requests a second, `a2a-live` and `combined` at
50,000 and 100,000. The Tokio arrangements were chosen at an earlier revision and are not screened again.

| Profile | Compared with | Workloads |
| --- | --- | --- |
| `balanced` | Tokio default; `tokio-e7` on `a2a-live`, `tokio-e7-inplace` on the others | all three |
| `mixed-compute` | `tokio-e7-inplace` and `tokio-e7-cap-pool` | `mcp-long`, `combined` |
| `io-responsive` | `tokio-e7` | `a2a-live` |

Measures and limits are those of ADR-001 as [`score.py`](../../score.py) applies them, the win measure `control` p99:
a profile qualifies on a load where every measure passes and that one is at least 5% better over its whole interval.
Scored by [`report.py`](report.py).

## Result

2026-12-28, turul-rt f616a98, turul-http 7a3943c, ten rounds: [`confirm-mask.tsv`](confirm-mask.tsv), scored into
[`confirm-mask.txt`](confirm-mask.txt). 280 runs, no failed, aborted or stranded request. One comparison on one load is
not scored: in round 8 one server of `combined-100k` completed more work than the rest.

Counts are measures passing, failing and inconclusive.

| Comparison | Load | Counts | `control` p99, native over Tokio | Qualifies |
| --- | --- | --- | --- | --- |
| `balanced` / Tokio default | `mcp-long` 30k | 13/0/0 | 0.20 | yes |
| | `mcp-long` 60k | 13/0/0 | 0.18 | yes |
| | `a2a-live` 50k, 100k | 5/1/7, 4/4/5 | 1.20, 1.44 | no |
| | `combined` 50k, 100k | 14/4/3, 14/5/2 | 0.11, 0.18 | no |
| `balanced` / tuned Tokio | all six | from 1/10/2 to 10/7/4 | 0.95 to 4.32 | no |
| `mixed-compute` / `block_in_place` | `mcp-long` 30k, 60k | 8/2/3, 11/0/2 | 1.03, 0.62 | no |
| | `combined` 50k, 100k | 9/1/11, 13/1/7 | 0.95, 0.83 | no |
| `mixed-compute` / separate runtime | `mcp-long` 30k, 60k | 11/1/1, 11/1/1 | 0.69, 0.56 | no |
| | `combined` 50k | 18/1/2 | 0.67 | no |
| `io-responsive` / `tokio-e7` | `a2a-live` 50k, 100k | 8/4/1, 5/4/4 | 1.28, 1.55 | no |

- Against Tokio's defaults, `balanced` has a fifth or less of the slowest-1% control delay on `mcp-long`, at equal CPU
  per request. On `a2a-live` it is behind on the slowest 1% of control requests.
- Against tuned Tokio, `mixed-compute` is ahead or level on most measures of the computing loads, but no load meets
  every limit.
- `a2a-live` remains behind: `io-responsive` narrows the gap that `balanced` leaves and does not close it.
- Held-stream events, timed from when due, reach the client far sooner from native in every comparison scored.
- The Tokio arrangements were chosen at an earlier revision, the workers were not pinned, and both ends share one
  machine.

## The three comparisons

The same rows, scored for each of ADR-001's three comparisons by [`three.py`](three.py) into [`three.txt`](three.txt),
which has CPU, p50, p99, cancellation and held events for every load, without the withdrawn measures. The second comparison was added after the runs. "All
limits" is every measure within its limit and `control` p99 at least 5% better.

| Comparison | Loads meeting all limits | Loads that do not | CPU a request |
| --- | --- | --- | --- |
| Native default against Tokio default | `mcp-long` 30k, 60k | `a2a-live` 50k, 100k; `combined` 50k, 100k | 1.01 to 1.02 |
| Profile against Tokio default: `mixed-compute` | `mcp-long` 30k, 60k; `combined` 100k | `combined` 50k (one p50 inconclusive) | 1.01 to 1.03 |
| Profile against Tokio default: `io-responsive` | none | `a2a-live` 50k, 100k | 1.03 |
| Tuned native against tuned stable Tokio | none | every load | 0.99 to 1.03 |

- `mixed-compute` against Tokio's defaults: every p99 passes on all four loads it was run on; cancellation p99 is 0.05 to
  0.34 of Tokio's.
- On `a2a-live` neither native's default nor `io-responsive` is shown within limits against Tokio's defaults: most tail
  measures are inconclusive, and the default's cancellation p99 at 100,000 fails at 1.65.
- One load of one tuned arm is not scored (unequal completed work).
- turul-rt `f616a98`; request scheduling on these arms has not changed since.
