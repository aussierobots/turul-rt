# The next-task slot apart from the wake rule

> **Stream and progress figures from the agent loads are withdrawn** (2026-12-28). The `stream` load (`a2a`,
> `a2a-live`, `combined`) and the `progress` load (`mcp-long`, `combined`) called a method that does not stream, and
> measured a one-event error reply counted as a success. Held events (`live`, `ticks`) and the runtime's own harness are
> not affected. **Everything else from these loads is provisional**, advantages included, until confirmed on corrected
> ones: arms were given the same requests, but of a load without that streaming work
> ([detail](../../../../docs/plans/performance-investigation.md)).

2026-12-28, on the Linux machine: AMD Ryzen 9 9900X, server on processors 0 to 3, load on 6 to 11 and 18 to 23, no
worker pinned. turul-rt at the source of the commit that adds this file (only tests changed after the binaries were
built), turul-http `fd118d9`. Hypotheses and stop conditions were written first
([ADR-009](../../../../docs/adr/ADR-009-executor-scheduling-policy.md) D13). `run.sh 5 5` produced `echo.tsv` and
`http.tsv`; `report.py echo.tsv http.tsv` prints `report.txt`.

## Echo without HTTP, default turns, five paired rounds

CPU a request against the queued hand-off with no slot (the default), at 50,000 and 100,000 requests a second.

| Slot | Wake rule | Scheduler setting | 50,000 | 100,000 |
| --- | --- | --- | --- | --- |
| none | hand-off | default | 1.00 | 1.00 |
| shared | hand-off | `next_task_slot=shared` | 1.02 | 1.03 |
| private, newest | hand-off | `private`, `next_task_newest=yes` | 1.00 | 0.99 |
| none | free | `worker-local` | 1.29 | 1.26 |
| shared | free | `worker-local-slots` | 1.36 | 1.29 |

**The free wake rule, not the slot, is what costs the CPU.** It nearly doubles context switches with or without a slot.

## A2A at 100,000 requests a second, five paired rounds

`control` p99, the measure named beforehand. "Short" is turns of 7 tasks with busy looks of 32 events.

| Setting | p99 | Against the same without the slot | Against tuned Tokio |
| --- | --- | --- | --- |
| default | 370 µs | | |
| default, private slot, newest | 314 µs | 0.86 [0.73, 1.00] | 1.80 [1.59, 2.03] |
| short | 261 µs | | 1.50 [1.30, 1.74] |
| short, private slot, newest | 209 µs | 0.81 [0.68, 0.95] | 1.21 [1.07, 1.37] |
| short, shared slot, newest | 227 µs | 0.80 [0.56, 1.14] | |
| `io-responsive` (short, `worker-local-slots`) | 249 µs | 0.95 [0.90, 0.99] against short | |
| Tokio, `event_interval` 7 | 171 µs | | |

CPU an operation is 16.15 to 16.32 µs for every native setting and 15.94 µs for Tokio. The scorer finds no measure
failing against the same setting without the slot; most are inconclusive at five rounds. Those above 1.05 by their
ratio, each with an interval too wide to show a change:

| Against the same without the slot | Measure | Ratio |
| --- | --- | --- |
| default, private slot | poll p50 | 1.09 [0.64, 1.85] |
| default, private slot | stream p50 | 1.06 [0.50, 2.25] |
| short, private slot | cancellation (release) p99 | 1.09 [0.63, 1.88] |
| short, shared slot | cancellation (release) p99 | 1.12 [0.42, 2.95] |
| short, shared slot | held-event delivery p99 | 1.08 [0.92, 1.26] |

## What this does and does not show

- The private slot, which the hypothesis names, lowers the primary measure by 14% with default turns and 19% with
  short ones. The stop condition also drops it if another measure is "more than 5% worse" and did not say whether a
  ratio that the runs cannot tell from 1 counts. Read on ratios alone, it is dropped. Read as the scorer reads a
  failure (shown worse), it advances. The second reading is taken, because confirmation applies ADR-001's limits
  unchanged, so it can cost a campaign and cannot produce a pass that was not earned.
- The shared slot with the newest task was an extra arm. It keeps the guarantee that a task is not held behind a long
  poll while a worker sleeps; its interval on the primary measure includes no difference. Its echo CPU was not measured
  with the newest task taking the slot.
- Native still fails tuned Tokio on `control` p99 and stream p99. Nothing qualifies.
- One load, one rate, five rounds. What a private slot does beside computing that never yields (`mcp-long`, combined)
  is not measured, and is where it could lose. Confirmation over ten rounds on all loads decides.
