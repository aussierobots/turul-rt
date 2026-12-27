# Computing tasks on workers of their own, with and without lending (2026-12-27)

`turul-http` `21139b4` on `turul-rt` `1ef0447`, Linux x86_64, server held to four CPUs whatever the thread count, load
on others. Run by [`compute-separation.sh`](../../compute-separation.sh), five runs an arm, 285 runs, no failures: the
mixed study of `turul-http`'s `ceiling.py` (30,000 short calls/s, control 100/s, about 3,000 stream ticks/s,
400 cancellations/s, and computing calls of 10 ms at 150/s, 40 ms at 40/s, or 10 ms at 600/s, which asks for about six
CPUs). Native and Tokio delivered the same ticks and cancellations. Raw rows: `all.tsv`.

Arms: `ioN-classM` is N native workers and M compute workers taking calls by their class; `-lendK` also lets K of the
serving workers run waiting computing tasks; `ioN-poolM` is a second runtime of M workers that the handler hands the
computation to; `short` is `worker-local-slots` with seven-task turns. Tokio's pool arms use `event_interval=7`.

## Overload (10 ms at 600/s)

Medians of runs; latencies are p99 in microseconds.

| Arm | computed/s | short | control | cancel | stream |
| --- | ---: | ---: | ---: | ---: | ---: |
| native, unseparated | 536 | 3,593,052 | 2,376,462 | 217,253 | 14,707 |
| tokio-e7, unseparated | 529 | 3,372,105 | 2,648,424 | 222,071 | 160 |
| native-io4-class2 | 273 | 447 | 204 | 260 | 57 |
| native-io2-class2 | 273 | 352 | 280 | 302 | 31 |
| native-short-class2 | 273 | 364 | 147 | 351 | 47 |
| tokio-e7-io2-pool2 | 274 | 347 | 170 | 349 | 28 |
| tokio-e7-io4-pool2 | 274 | 408 | 148 | 326 | 66 |
| native-io4-class2-lend1 | 404 | 1,121 | 632 | 515 | 75 |
| native-io4-class2-lend2 | 454 | 2,965 | 2,648 | 2,287 | 417 |
| native-io4-class2-lend3 | 463 | 3,528 | 3,028 | 3,117 | 1,247 |
| native-io4-class4 | 457 | 1,184 | 900 | 1,342 | 142 |
| tokio-e7-io4-pool4 | 475 | 1,118 | 627 | 1,056 | 68 |

- Separation keeps short, control and cancellation p99 under half a millisecond in overload, against seconds, at about
  half the compute throughput.
- What is timed: `short` is cut to the 4 s computing burst; `control`, `cancel` and `stream` cover the whole 10 s run,
  so they understate what the burst does to them.
- Against Tokio with a pool of its own there is no consistent leader, and five runs do not show that two are equal. On
  six threads, `native-short-class2` and `tokio-e7-io4-pool2` overlap run for run on short, control and cancel p99, with
  native's stream p99 lower (47 against 66). On four threads, `native-io2-class2` against `tokio-e7-io2-pool2`: short
  and stream level (352 and 347, 31 and 28), control higher on native (280 against 170), cancel lower (302 against 349).
- An earlier run of this study had native's latency below Tokio's. That did not repeat with the current harness, in which
  both send equal ticks.
- Lending raises compute throughput and gives back latency. Four compute workers without lending (`class4`) computed as
  much as two with two lent, with less than half the short p99 and a third of the control p99. Lending one (404/s) is a
  point between `class2` and `class4`, not better than either. There is no arm with three compute workers, so whether
  lending one is worth more than a third is not known.
- At about 460 to 475/s, `tokio-e7-io4-pool4` computed more than `native-io4-class4` with lower latency.

## Within capacity

| Arm | short, 10 ms | control, 10 ms | short, 40 ms | control, 40 ms |
| --- | ---: | ---: | ---: | ---: |
| native | 450 | 108 | 295 | 156 |
| native-short | 226 | 83 | 236 | 101 |
| native-io4-class2 | 429 | 150 | 423 | 143 |
| tokio-e7 | 5,538 | 154 | 3,929 | 855 |
| tokio-e7-io2-pool2 | 361 | 205 | 382 | 199 |
| tokio-e7-io4-pool2 | 1,046 | 142 | 432 | 157 |

- Unseparated native is as good as or better than every separated arm, and `native-short` is the best short p99 here.
  Unseparated Tokio needs a pool to reach a millisecond.
- CPU: native used about 1.69 cores to Tokio's 1.60 to 1.67 for the same completed work, up to 6% more.
- One compute worker (`class1`, `pool1`) cannot keep up with 150/s of 10 ms calls (about 137 completed, p99 0.4 s or
  more), so those arms did not do equal work.
- One machine, loopback load, one request shape for the computing calls.

## Control workers

`turul-http` `5ae5e1e` on `turul-rt` `14a4a71`, a second run of 105, no failures, raw rows in `control.tsv`. In the
`-control1` arms the server spawns each control request as a `Control` task and native has one worker for them; the
other arms handle it in the connection's task. Compare only within this table. Control p99, microseconds:

| Arm | 10 ms, 150/s | 40 ms, 40/s | overload |
| --- | ---: | ---: | ---: |
| native | 129 | 138 | 2,387,494 |
| native-control1 | 502 | 233 | 2,518,937 |
| native-io4-class2 | 139 | 168 | 199 |
| native-io4-class2-control1 | 314 | 424 | 353 |
| tokio-e7-io4-pool2 | 145 | 118 | 145 |

- Control p99 was higher in the `-control1` arms, except in unseparated overload where it took seconds with or without.
  The study cannot say why: those arms differ in two things at once. The server spawns a scoped task and awaits it,
  where the others run the request in the connection's task, and the task runs on another worker. It does not show that
  a control worker is of no use; it shows no benefit.
- A control worker cannot help while the serving workers are held: they still read the request.
- It stays off.
