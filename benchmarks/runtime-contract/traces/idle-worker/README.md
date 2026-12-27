# Whether a worker is free while a woken task waits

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
