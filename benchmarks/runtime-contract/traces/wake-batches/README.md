# Wake-ups and batches of socket events

2026-12-28, the Linux machine of [`next-task`](../next-task/README.md), the same sources. Counted before any change,
as [ADR-009](../../../../docs/adr/ADR-009-executor-scheduling-policy.md) D14 sets out. `patch.py` adds the counting to
a throwaway copy, `count.sh` runs it, [`counts.txt`](counts.txt) has the totals.

> **The load is not the one intended.** Its `stream` requests were answered with a one-event error
> ([detail](../../../../docs/plans/performance-investigation.md)). The counts show how native wakes under that mix and
> are to be taken again on the fixed load before a change is judged by them.

| Settings | Wake-ups asked | made | found nothing to run | tasks taken from another worker |
| --- | --- | --- | --- | --- |
| default | 1,922,328 | 207,556 | 40% of those made | 40% of those run |
| 7-task turns, 32-event cap | 1,880,001 | 188,312 | 44% | 29% |
| the same, private next-task slot | 1,756,721 | 183,071 | 41% | 28% |

- Nine in ten requests to wake are already suppressed, because a woken worker has not yet looked for work.
- **About four in ten wake-ups that are made find nothing to run.**
- Under the default, two in three batches from an idle wait that woke anything woke two tasks or more, 16 on average.
- Both conditions D14 sets for trying one request to wake at the end of a batch are met on this load. What Tokio's
  workers find after being woken has not been counted, so this is not yet shown to be a difference from Tokio.
