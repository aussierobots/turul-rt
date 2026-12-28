# `mcp-long` past capacity

> **Stream and progress figures from the agent loads are withdrawn** (2026-12-28). The `stream` load (`a2a`,
> `a2a-live`, `combined`) and the `progress` load (`mcp-long`, `combined`) called a method that does not stream, and
> measured a one-event error reply counted as a success. Held events (`live`, `ticks`) and the runtime's own harness are
> not affected. **Everything else from these loads is provisional**, advantages included, until confirmed on corrected
> ones: arms were given the same requests, but of a load without that streaming work
> ([detail](../../../../docs/plans/performance-investigation.md)).

How each arrangement behaves when offered more than it can carry: what it completes, what it refuses, how long control
and cancellation wait, and how soon it is back to normal. Written before the runs; results follow the plan.

## Plan

Linux, four serving workers, server on four CPUs, load generator on twelve others. Every arrangement has those four
CPUs and no more, whatever threads it starts. [`run.py`](run.py) reuses the loads of `turul-http`'s RPC harness.

| Arrangement | Native | Tokio |
| --- | --- | --- |
| As configured by default | defaults; `SUMMON=any`; `worker-local-slots` with `TURN=adaptive:50` | defaults |
| A handler hands its worker on | none | every 7 tasks, `block_in_place` ([`inplace.py`](inplace.py)) |
| Computing on 4 threads of its own | 4 compute workers, `work` calls classified `Cpu` | every 7 tasks, a second runtime of 4 workers |
| The same, admitting 64 `work` calls | as above, `try_reserve`, limit 64 | as above, `try_reserve`, limit 64 |

Admission is put into a scratch copy of the RPC server by [`admit.py`](admit.py): a `work` call reserves a place and
is answered 503 without one. A handler that computes without yielding in the connection's own task never has more than
one call for each worker under way, so admission alone bounds nothing there and is not measured alone.

Loads: `steady`, `mcp-long` at 60,000 (within capacity) and 100,000 requests a second (past it), 8 s with 2 s warm-up;
`burst`, `mcp-long` at 50,000 with a further 99,000 a second of its short requests from 3 to 7 s of 16. Five rounds,
the first server rotating by round.

Control is offered twice at 500 a second: `control` on 4 connections, as in earlier runs, and `probe` on 64. A request
is timed from when it was due, so on 4 connections a reply slower than 8 ms queues the next one in the generator;
`probe` queues only past 128 ms and stands for the server.

The rows and [`report.txt`](report.txt) call the second and third native arrangements `native-mixed-compute` and
`native-mixed-compute-2`, after the profiles that held those settings at the revision measured.

## Criteria, fixed beforehand

From ADR-001 (Confirmation), applied to the same arrangement of each backend:

| Measure | Holds when |
| --- | --- |
| `probe` p99 and cancellation release p99 past capacity | native at most 1.05 times Tokio |
| Recovery after the burst | `probe` p99 back within twice its figure before the burst, and staying there, within 30 s |
| Failures | none but refusals; no handler left running |
| Refusing work is not the gain | with admission, successful completions at least 0.95 times those without |

Completions are successful replies that arrived in the window, so a refused or late request is not counted as done.

**Stop.** One campaign: no further arrangements or limits. Where native does not hold, say what the figures show and
what they do not, and stop.

## Results

2026-12-28, turul-rt 5a4238c, turul-http e0f6bbd, five rounds: [`steady.tsv`](steady.tsv), [`burst.tsv`](burst.tsv),
summarised by [`report.py`](report.py) into [`report.txt`](report.txt). Native's profiles were chosen by
`TURUL_RT_NATIVE_PROFILE`. Five rounds screen a difference; they are not a confirmation.

**Within capacity** (60,000 a second), `probe` p99:

| Arrangement | Native | Tokio |
| --- | --- | --- |
| Defaults | 1.8 ms | 11.3 ms |
| `SUMMON=any` / `block_in_place` | 1.0 ms | 1.8 ms |
| slots `adaptive:50` / second runtime | 1.0 ms | 1.9 ms |
| Compute workers / with admission | 1.6 / 1.6 ms | |

**Past capacity** (100,000 a second):

| Arrangement | Done a second, native / Tokio | `probe` p99, native / Tokio | Cancellation p99, native / Tokio |
| --- | --- | --- | --- |
| Defaults | 89,200 / 90,400 | 23 / 17 ms | 26 / 15 ms |
| Computing on 4 threads | 75,400 / 87,700 | 23 / 13 ms | 22 / 14 ms |
| The same, admitting 64 | 85,200 / 93,200 | 15 / 6.5 ms | 14 / 7.7 ms |

| Criterion | Result |
| --- | --- |
| Control and cancellation past capacity, native at most 1.05 times Tokio | **fails** in every arrangement: `probe` p99 1.3 to 2.3 times, cancellation 1.5 to 1.9 |
| Recovery within 30 s | holds: every arrangement, worst 8.5 s; a median of 2.5 s or less |
| Failures, handlers left running | none |
| Admission is not the gain | holds on all completions (1.13 native, 1.06 Tokio), but **`work` calls completed fell to 0.60 (native) and 0.72 (Tokio)**: the better control figures are bought by refusing computing |

- `SUMMON=any` does within capacity what slots with `adaptive:50` does.
- Native's compute workers gain nothing within capacity and, past it, complete 14% less than Tokio's second runtime.
- **The 4-connection `control` median of 859 ms is mostly the load generator's own queue**, and no connection is
  starved. Since traced ([why a busy connection waits](../busy-connection-waits/README.md)): past capacity a connection
  that sends again soon after a reply is served in milliseconds on both backends, longer on native, and once that
  passes the 8 ms between its requests the generator's queue grows. So `probe`, on connections each used every 128 ms,
  stands for connections left idle and not for the server as a whole. This also qualifies the capacity runs' 0.22 s and
  1.9 s.
- Not covered: the 10 minutes at twice saturation of ADR-001; the load generator's processor use was not recorded.
