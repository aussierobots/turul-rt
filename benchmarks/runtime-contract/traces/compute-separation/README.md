# Computing tasks on workers of their own (2026-12-26)

`turul-http` `98d3914` on `turul-rt` `3a76021`, Linux x86_64, server held to four CPUs whatever the thread count, load
on others. Run by [`compute-separation.sh`](../../compute-separation.sh), five runs an arm: the mixed study of
`turul-http`'s `ceiling.py` (30,000 short calls/s, control 100/s, 200 ticking streams, cancellations, and computing
calls of 10 ms at 150/s, 40 ms at 40/s, or 10 ms at 600/s, which asks for about six CPUs). Raw rows: `all.tsv`.

Arms: `ioN-classM` is N native workers and M compute workers taking calls by their class; `ioN-poolM` is a second
runtime of M workers that the handler hands the computation to; `short` is `worker-local-slots` with seven-task turns.
Tokio's pool arms use `event_interval=7`.

Medians of runs, microseconds. Overload, the arms that computed about 272 calls/s:

| Arm | short p99 | control p99 (range) | cancel p99 | stream p99 |
| --- | --- | --- | --- | --- |
| native-short-class2 | 530 | 294 (241-320) | 422 | 54 |
| native-io2-class2 | 525 | 389 (349-415) | 442 | 44 |
| native-io4-class2 | 568 | 346 (343-387) | 406 | 77 |
| tokio-e7-io2-pool2 | 716 | 528 (448-539) | 625 | 59 |
| tokio-e7-io4-pool2 | 745 | 365 (279-453) | 642 | 182 |

Unseparated arms in overload, native and Tokio alike, computed about 530 calls/s with short and control p99 of 1.8 to
3.5 seconds.

Within capacity (10 ms at 150/s):

| Arm | short p99 | control p99 | cancel p99 | stream p99 |
| --- | --- | --- | --- | --- |
| native | 486 | 159 | 188 | 59 |
| native-io4-class2 | 648 | 292 | 402 | 88 |
| tokio-e7 | 6,558 | 1,623 | 4,968 | 181 |
| tokio-e7-io2-pool2 | 691 | 547 | 670 | 66 |
| tokio-e7-io4-pool2 | 1,036 | 223 | 467 | 180 |

- Separation protects short, control and cancellation latency in overload, at about half the compute throughput. Tokio
  with a pool of its own gets the same kind of protection; native's was lower in these medians.
- Within capacity, separation did not help native, which was already at or below every other arm unseparated.
- One compute worker (`class1`, `pool1`) cannot keep up with 150/s of 10 ms calls (about 137 completed, p99 0.4 s or
  more), so those arms did not do equal work.
- CPU is not comparable between backends here: native delivered about 6,300 stream events/s and Tokio about 4,000 (the
  harness's ticks; timer granularity is the likely cause, not verified), and native used 0.9 CPUs to Tokio's 0.6.
- One machine, loopback load, one request shape for the computing calls. Lending idle workers and protected control
  capacity are not built.
