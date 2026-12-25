# Which wakes move native workers under the CPUs 0-3 mask: scheduler trace, oats, 2026-12-26

turul-rt a6b20ef, turul-http de80308, server on CPUs 0-3, load on the other die, a2a-live-100k; native hand-off tasks:7 uncapped against tokio e7; 4 runs each, `perf record -a` of sched_waking, sched_migrate_task, sched_switch for 3 s a run. Figures: an.txt, native / tokio. A first analysis was corrected after a check (stopper moves mislabelled, episodes opened before placement); the check re-read 4 of the 8 traces independently, not the corrected script.

Native / tokio: worker migrations 1657 / 190 a second; two workers on one CPU 2.1-4.2% / 0.3-1.5% of the time; onsets of sharing 141 / 17 a second.

## Share of worker migrations
- wake by another worker: 56% / 58%
- the stopper (migration/N) moving a running worker, consistent with active balancing: 25% / 36%
- wake by async-io: 14% / none
- wake by load generator: 3% / 6%
- other: 2% / under 1%; watcher 0%
Per wake, async-io's move the worker 18.6% of the time, another worker's 5.0%, the load generator's 1.8%: async-io makes 6% of wakes and 14% of migrations.

## Onsets of two workers on one CPU
- stopper moving a running worker: 48% / 39%
- wake by another worker, onto the woken worker's previous CPU: 46% / 54%
- the rest 6% / 7% (async-io wakes 1%)
By time shared, episodes started by a wake without a move dominate: 76% / 78% (74-78% / 73-90% by run); the stopper's 15% / 12%. Native episodes over 500 us: 15% of episodes, 75% of shared time.

## What preempts a worker
Native 792 a second: the stopper 53%, async-io 38%, watcher 6%. Tokio 74: the stopper 93%. A preempted worker here means switched out while runnable; a yield is not told apart.
async-io's preemptions are not followed by a move of the preempted worker (1 case in 1763 in the two runs checked).

## Answers
- Which wakes move workers: mostly other workers' (56%), then async-io (14%); watcher none, load generator 3%.
- Load balancer: the stopper's moves are a quarter of migrations and about half of onsets, but start only 15% of shared time. It does not account for the rest.

## Inferred, or not shown
- What native has that tokio lacks: async-io's wakes (which move a worker 3.7 times as readily as a worker's) and its preemptions. Whether these cause the extra stopper moves or the extra wake moves indirectly, by occupying a CPU, is not shown; nor what removing async-io would give.
- Who asks the stopper to run is not in the trace.
- Attribution: a move within 50 us of a wake, by the waking thread, counts as that wake's. The load generator's wakes run in its context (loopback). Wakes arriving while a worker is still switching out are now counted.
