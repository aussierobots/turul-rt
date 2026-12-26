# What a message costs on each path, oats, 2026-12-26

Linux, Ryzen 9 9900X. `msg/.../slot/spread/<pairs>` of the contract harness: tasks exchange messages over a
hand-written one-slot channel, so the channel is the harness's own on every side.

## One worker, where no task can move (`counts.tsv`)

Binaries of the message runs (`0f0518e`; plain Tokio `e8610b8`), one core, three runs each, medians, 64 pairs. Counts are
over the whole process per message, warm-up included. Columns of the file: series, pairs, ns, instructions, cycles,
cache misses.

| Path | ns a message | instructions |
| --- | --- | --- |
| plain Tokio | 70.9 | 620 |
| Turul on Tokio | 80.7 | 772 |
| native, `worker-local-handoff` | 106.1 | 954 |
| native, `worker-local-watched` | 109.8 | 973 |

Sampled on instructions (one run each, not kept in the repository): on Turul on Tokio `AtomicWaker::register`, which
plain Tokio's profile does not have, was 17% of samples; on native, the run queue's `push` and `pop` together were
31% to 32%. Sample shares are not instruction counts of a function: removing the repeat registration below saved about
24 instructions a message, not 17% of 772.

## The wrapper registering its abort waker once (`wrapper.tsv`)

The harness built twice on the same machine from the commit this report is in, without and with the change in
`turul-rt-core/src/task.rs`, five alternating runs each. Columns: build, workload, workers, unit, median of the run,
instructions a message.

| Turul on Tokio, 64 pairs (spawn: trivial tasks) | before | after |
| --- | --- | --- |
| ns a message, 1 worker | 81.1 (81.0 to 81.1) | 73.0 (72.9 to 73.0) |
| ns a message, 12 workers | 14.6 (11.7 to 15.1) | 12.6 (10.4 to 13.4) |
| instructions a message, 1 worker | 774 | 749 |
| spawn, ns a task, 6 workers | 598 (590 to 606) | 598 (597 to 601) |

The 12-worker runs overlap and show no difference by themselves. On one worker the time fell 10% and the instructions 3%, which fits the
saving being in atomic operations; cycles were not counted in these runs. The measured change also gained one line
afterwards, clearing the kept waker when a task ends.
