# Native against tokio stacking under the CPUs 0-3 mask, oats, 2026-12-25

turul-rt a6b20ef, turul-http de80308 (the placement run's binaries), server on CPUs 0-3, load on the other die, a2a-live-100k, hand-off tasks:7 uncapped, 12 rounds, arm order rotated, every run sampled each 2 ms, no failures.

Medians: as is / WATCH=100000 / SUMMON=never / DRIVER=mio / DRIVER=reactor / tokio e7
- worker migrations/s: 1680 / 1561 / 1765 / 1859 / 1230 / 140
- % samples with two runnable workers on one CPU: 4.0 / 4.0 / 4.9 / 7.0 / 7.1 / 0.40
- worker run-queue wait ms/s: 42 / 46 / 50 / 77 / 68 / 3.4
- poll p99 us: 484 / 637 / 693 / 1167 / 1204 / 318
- send p99 us: 554 / 650 / 742 / 1286 / 1296 / 398

## What the data shows
- The watcher is not the main cause: at a 100 ms period it runs 10 times a second instead of 920, and sharing (4.0%) stays, migrations 1561 against 1680. mio and reactor have no watcher and share more (they change the driver too).
- None of the settings brings native near tokio; every native arm keeps an async-io thread (2500 to 4800 timeslices/s, 350 to 480 migrations/s of its own) that tokio has no counterpart of.
- async-io runnable on a worker's old CPU (CPU differing against the same at both samples; a move away and back between samples is missed): 6.4% against 5.5% (reactor 5.8 against 3.9). Weak either way. reactor halves async-io timeslices (4753 to 2486/s) with 27% fewer migrations but more sharing; confounded by the driver.
- Another worker was runnable on the old CPU at one sample or the other in 44% of moved intervals against 4% of stayed (tokio 47 against 0.4). This does not show what stacked them.

## Which thread's wakes move workers
Not established. Wakes and migrations happen between 2 ms samples; attributing them needs scheduler tracing (sched_waking, sched_migrate_task), which needs tracing permission on oats. The async-io thread is neither shown nor excluded; no setting removes it.

## Also
Among the native arms p99 does not follow sharing alone. WATCH=100000 and SUMMON=never have higher median poll p99 (637, 693 against 484), higher than as is in 9 and 10 of 12 rounds, not every round; mio and reactor (about 1.2 ms) are higher in 12 of 12, with more sharing. Why was not examined. Ranges are in an.txt for latency only.
