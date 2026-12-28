# Qualification of each workload

> **Stream and progress figures from the agent loads are withdrawn** (2026-12-28). The `stream` load (`a2a`,
> `a2a-live`, `combined`) and the `progress` load (`mcp-long`, `combined`) called a method that does not stream, and
> measured a one-event error reply counted as a success. Held events (`live`, `ticks`) and the runtime's own harness are
> not affected. **Everything else from these loads is provisional**, advantages included, until confirmed on corrected
> ones: arms were given the same requests, but of a load without that streaming work
> ([detail](../../../../docs/plans/performance-investigation.md)).

Each profile is judged on its own workload, stable Tokio tuned for that workload with as many candidates as native.
The candidates, the rule that picks one and the measures of the confirmation runs are written here before any run.

## Screen

Three rounds at the higher load on the Linux machine, four workers, server on four CPUs (unpinned), [`run.sh`](run.sh)
`screen`. Computing on workers of its own counts as an arrangement and is offered to both sides.

| Workload, profile | Native candidates | Stable Tokio candidates |
| --- | --- | --- |
| `mcp-long-60k`, `mixed-compute` | the `mixed-compute` preset; slots, `tasks:7`, 32 events; slots, `adaptive:50`; hand-off, `tasks:7`, 32 events; slots, `tasks:7`, 32 events, computing on 4 workers | defaults; every 7 tasks; every 7 tasks, computing on 4 workers; the same with 32 busy events; every 7 tasks, `block_in_place` |
| `a2a-live-100k`, `io-responsive` | default; slots, `tasks:7`, 32 events; hand-off, `tasks:7`, 32 events; slots, `tasks:7`; slots, `adaptive:50` | defaults; every 7 tasks; 32 busy events; every 7 tasks and 32 busy events; every 7 tasks, shared queue every 7 |

`mixed-compute` below names the workload. Its confirmed native setting is `worker-local-slots` with `adaptive:50`; the
profile then of that name, screened here as `native-preset`, was the default with `SUMMON=any`.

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

## What the Tokio arrangements are

Every server here is the same RPC server on Turul's contract, so these runs compare two backends. They do not compare
Turul with an application written on Tokio directly.

| Kind | Arrangement | Exactly |
| --- | --- | --- |
| Default | `tokio-default` | no setting |
| Settings only | `tokio-e7` | `TURUL_RT_TOKIO_EVENT_INTERVAL=7` |
| Application changed | `tokio-e7-inplace` | every 7 tasks, and the handler computes inside `block_in_place` |
| Application changed | `tokio-e7-cap-pool` | every 7 tasks, 32 busy events, and computing sent to a second runtime of 4 workers |
| Experimental | `tokio-research` | the chosen arrangement in a `--cfg tokio_unstable` build, `EAGER_DRIVER_HANDOFF=1` |

Native's arrangements are settings only; none changes the handler.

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

## Confirmation, one worker pinned to each CPU

Same revisions, ten rounds: [`confirm-pinned.tsv`](confirm-pinned.tsv), [`confirm-pinned.txt`](confirm-pinned.txt).
The arm with 4 compute workers did not run: the RPC harness refuses to pin a server with 8 worker threads. What is left
against native's `mixed-compute` setting is `block_in_place`, which, as noted before these runs, cannot do well pinned,
so the `mixed-compute` cases that qualify here (`mcp-long` 30k, `combined` 50k) are not a lead over a tuned Tokio. Two
other cases were not scored: one round was offered less than its load in full, one did unequal work.

| Comparison | Workload | Counts | `control` p99 | Qualifies |
| --- | --- | --- | --- | --- |
| Out of the box | `mcp-long` 30k, 60k | 13/0/0, 13/0/0 | 0.19, 0.15 | yes |
| | `a2a-live` 50k, 100k | 6/0/7, 4/7/2 | 1.10, 1.81 | no |
| | `combined` 50k, 100k | 16/1/4, 14/4/3 | 0.05, 0.17 | no, p50 limits failed |
| `io-responsive` | `a2a-live` 50k, 100k | 12/0/1, 6/2/5 | 0.88, 1.27 | no |

## Capacity

Three rounds, load generator and server on one machine, so the capacity of this set-up: [`capacity.tsv`](capacity.tsv),
[`capacity.txt`](capacity.txt). The figures are rates that were held or not among those offered, not maximum capacity, so
they show no throughput difference and do not show there is none.

- `a2a-live`: every server held 300,000 requests a second, the highest offered; the limit was not found. Native's
  server cores were up to 3% above Tokio's at each rate.
- `mcp-long`: every server held 80,000 and none held 100,000, where computing fills the four CPUs.
- Past capacity, native's `control` p99 is the worse one. At 100,000 `mcp-long` it was 0.22 s on native's defaults and
  1.9 s on the `mixed-compute` setting, against 0.02 s on either Tokio; three rounds, not in full load, not scored. No
  admission limit or compute pool was on.
  The `control` load there is on 4 connections and timed from when due, which inflates it; see
  [`traces/overload`](../overload/README.md) for what the server did, with admission and compute threads on.

## What this says

- Out of the box, native leads Tokio on its defaults on `mcp-long` at both loads and placements (three of four cases
  meet every limit, the fourth has one inconclusive measure), and is behind on `a2a-live` request latency.
- `mixed-compute`: faster `control` p99 than a tuned Tokio on `mcp-long` at 60,000, but no case meets every limit against
  the best Tokio arrangement measured. Not qualified.
- `io-responsive`: not qualified.
- CPU per request: native costs 2.0% to 2.9% more than Tokio on `a2a-live` in the confirmation runs, every interval
  above 1; on `mcp-long` it is within 1.2% either way. No throughput gain was shown, so the framework gate of 15%
  better throughput or CPU is not met on these workloads.
