# Whether a worker is free while a woken task waits

> **Stream and progress figures from the agent loads are withdrawn** (2026-12-28). The `stream` load (`a2a`,
> `a2a-live`, `combined`) and the `progress` load (`mcp-long`, `combined`) called a method that does not stream, and
> measured a one-event error reply counted as a success. Held events (`live`, `ticks`) and the runtime's own harness are
> not affected. **Everything else from these loads is provisional**, advantages included, until confirmed on corrected
> ones: arms were given the same requests, but of a load without that streaming work
> ([detail](../../../../docs/plans/performance-investigation.md)).

A woken connection task on `a2a-live` can wait a few hundred microseconds while the server uses under half its CPU
([`a2a-waits`](../a2a-waits/README.md)), and the earlier probe did not show whether another worker was free.

## Rule, fixed before the run

The case is native's best A2A setting (`worker-local-slots`, `tasks:7`, 32 busy events) on `a2a-live-100k`, four
workers on four CPUs; the short-turn candidate and the default are reported beside it. Over task waits of at least
100 µs, each instant of waiting is one of:

- **asleep**: a worker is asleep and none has been woken;
- **coming**: a woken worker has not started running yet;
- **busy**: every worker is running.

| Result | Then |
| --- | --- |
| asleep and coming together under 10% of waiting time | workers are busy while requests wait; no change to waking or stealing is made |
| otherwise, asleep the larger | the first change is to when sleeping workers are woken |
| otherwise, coming the larger | the first change is to how soon a woken worker arrives |

A change stays only if it improves `a2a-live` p99 by 10% or more in unprobed paired runs, with no loss beyond the
limits on the other loads, cancellation, control and streaming included. If the probe moves poll p99 by more than 20%,
the shares are indicative only.

## Found

2026-12-27, turul-rt 221cd26, turul-http e390e2b, six rounds on the Linux machine.
[`report.txt`](report.txt) is `an.py`'s output, medians of runs; the request figures are in [`rows.tsv`](rows.tsv).

Waiting of at least 100 µs, by what the other workers were doing:

| Setting | asleep, none woken | woken, still coming | busy | By run, asleep and coming |
| --- | --- | --- | --- | --- |
| `tuned` (the case) | 0% | 9% | 91% | 7 to 12% |
| short turns | 0% | 9% | 91% | 8 to 12% |
| default | 0% | 15% | 85% | 12 to 20% |

**By the rule, no change is made to waking or stealing.** Five of the six `tuned` runs are under 10% and one is over, so
it is a close call rather than a clear one.

- A sleeping worker is not left unwoken while a task waits, in any setting, although some worker is asleep for about 70%
  of the whole run.
- Slow waits are queues behind work with every worker running: a median of 36 tasks ahead for `tuned`.
- The longest waits differ. For `tuned` a woken worker was still coming for 18% of the waiting in waits of 250 µs and
  more, and 32% of 500 µs and more (a few thousand of 1.8 million). About 230 wake-ups a run take over 100 µs to arrive,
  against 8 µs at p99; 27% of those went to a CPU where another worker was running, against 5% of the prompt ones. Of
  waits of 500 µs and more, 34% were queued on a worker sharing its CPU, against 1.7% of all waits. These are
  associations; no cause is tested.
- While one woken worker is on its way no second one is woken. That covers 2% of slow waiting for `tuned`, 10% for the
  default.

## Limits

- The probe moved poll p99 by 2 to 7%.
- One placement (four-CPU mask) and one rate.
- Waits of every task are counted, not only connection tasks, and each waiting task counts a late worker again.
- "Asleep" is listed as having nothing to run, which includes the worker waiting in the reactor.
- A worker's CPU is the one it was on when it last started a task.

Raw data, compressed: `idle-worker-2026-12-27/raw.tar.zst` in the evidence folder of the Linux machine, with one copy,
SHA-256 `097a30a3198b6f7989fd2b7ee4a1f08cd1049b3f3a3752ba54d3019da57e4799`.
