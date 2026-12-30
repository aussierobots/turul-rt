# The three comparisons

2026-12-30, the measuring machine (x86_64 Linux), server on four processors, workers unpinned, load generators on their own. turul-rt `78b2e48`, `turul-http` `e80d2bc`, workload version 4, scoring rules 3. Ten paired rounds, 4 s not measured then 8.5 s measured, 500 control requests a second. 330 rows, every one validated; every reply of every load was also read whole before the run; no build ran on the machine meanwhile. [`run.sh`](run.sh) runs it, [`arms.json`](arms.json) was committed before the run, [`report.py`](report.py) prints every figure from [`rows.tsv`](rows.tsv). Not independently checked.

## Pass, fail and inconclusive measures

Inconclusive is no finding either way; it does not show the two as equal.

| Load | Native default / Tokio default | Native profile / Tokio default | Tuned native / tuned Tokio |
| --- | --- | --- | --- |
| `mcp-long` 30k | 13 / 0 / 0 | 13 / 0 / 0 | 10 / 0 / 3 |
| `mcp-long` 40k | 12 / 0 / 1 | 13 / 0 / 0 | 11 / 1 / 1 |
| `combined` 50k | 19 / 0 / 4 | 23 / 0 / 0 | 13 / 1 / 9 |
| `combined` 75k | 12 / 5 / 6 | 21 / 1 / 1 | 20 / 1 / 2 |
| `a2a-live` 50k | 7 / 5 / 3 | 7 / 6 / 2 | 7 / 6 / 2 |
| `a2a-live` 100k | 6 / 4 / 5 | 7 / 3 / 5 | 9 / 2 / 4 |
| `mcp-stream` 19k | 2 / 4 / 1 | 4 / 3 / 0 | 3 / 1 / 3 |

| Load | Profile | Tuned native | Tuned Tokio |
| --- | --- | --- | --- |
| `mcp-long` | `mixed-compute` | `mixed-compute` | `event_interval=7`, `block_in_place` |
| `combined` | `mixed-compute` | short turns, shared newest-task slot | `event_interval=7`, `block_in_place` |
| `a2a-live` | `io-responsive` | short turns, shared newest-task slot | `event_interval=7`, `global_queue_interval=7` |
| `mcp-stream` | `io-responsive` | short turns, shared newest-task slot, not screened on this load | `event_interval=7`, `global_queue_interval=7`, not screened on this load |

## Every failing measure of tuned against tuned

The figure is native over tuned Tokio; `release` is how long a cancelled request takes to be released.

| Load | Failing measures |
| --- | --- |
| `mcp-long` 30k | none (three inconclusive) |
| `mcp-long` 40k | control p50 1.15 |
| `combined` 50k | held-stream p99 from due 1.17 |
| `combined` 75k | held-stream p99 from due 1.24 |
| `a2a-live` 50k | **release p99 2.03**, release p50 1.20, stream p99 1.56, send p99 1.31, poll p99 1.29, control p99 1.27 |
| `a2a-live` 100k | stream p99 1.15, release p50 1.20 |
| `mcp-stream` 19k | progress p99 1.19 |

## What they say

- **Qualification is not met.** Tuned native fails at least one measure on six of the seven loads.
- **`a2a-live` 50k is where native is behind**, in all three comparisons. Tuned: p99 of send, poll, control and stream is 27 to 56 in a hundred higher (control 126 against 97 µs, stream 573 against 360 µs).
- **Computing loads, within capacity:** native's defaults and profile are far ahead of Tokio's defaults (control p99 0.08 to 0.18 of Tokio's on `mcp-long`). Against tuned Tokio with `block_in_place` the lead is small or not settled.
- **`mcp-stream`:** native's default is behind default Tokio (control p99 1.94); tuned, only progress p99 fails (1.19).
- **CPU** is within the limit on all but the profile on `a2a-live` 50k (1.04) and on `mcp-stream` (1.05).
- **Held-stream timing from due** (`live_due`) favours native widely at p50 against every Tokio arm (about 50 to 170 µs against about 800 µs). Tokio's millisecond timer is the likely reason; that was not measured, so read it as a timer difference, not scheduling.
