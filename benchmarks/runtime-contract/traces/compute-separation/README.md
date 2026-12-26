# Computing tasks on workers of their own, first screen (2026-12-26)

`turul-http` `88aefb8` on `turul-rt` `3a76021`, Linux x86_64, server held to four CPUs, load on others; the mixed study of
`turul-http`'s `ceiling.py` (30,000 short calls/s, control 100/s, and computing calls of 10 ms at 150/s, 40 ms at 40/s,
or 10 ms at 600/s, which asks for about six CPUs). The harness at that revision sent a body its server did not classify
(fixed in `turul-http` `98d3914`); the copy run here built the body compactly, which is that change to the load.

Arms: `native` (4 workers), `sep22` (2 workers + 2 compute), `sep42` (4 + 2), `sep44` (4 + 4), `tokio`, `tokio-e7`
(`event_interval=7`), 4 workers each. Two runs an arm (three for `native` at 10 ms; the time box ended the rest), so
differences smaller than several times over are not resolved. No Tokio arm computes on a pool of its own.

Medians of runs, microseconds (`sep2.tsv`):

| Case | Arm | computed/s | short p99 | control p99 |
| --- | --- | --- | --- | --- |
| 10 ms, 150/s | native | 150 | 522 | 171 |
| | sep22 | 150 | 553 | 333 |
| | tokio-e7 | 150 | 6,345 | 5,735 |
| overload | native | 524 | 2,468,189 | 2,130,347 |
| | sep22 | 272 | 488 | 352 |
| | sep42 | 272 | 535 | 333 |
| | sep44 | 437 | 1,482 | 1,143 |
| | tokio-e7 | 532 | 3,325,130 | 2,422,607 |

Within capacity, separation did not help native: it already answers short and control calls in under a millisecond, and
the split arms were no better. In overload, separation kept short and control calls under 1.5 ms where every unseparated
arm took seconds, and computed less: the computing calls waited instead.
