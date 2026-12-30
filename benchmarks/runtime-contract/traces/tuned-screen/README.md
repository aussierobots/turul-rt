# Screen of tuned arms, both sides

**Not scorable under the current rules:** these runs measured 3.5 s, under the 8 s a comparison now needs, so `report.py` refuses the rows. The figures are what was reported then. The comparisons that stand are in [`three-comparisons`](../three-comparisons/README.md).

Chooses the one arm a side and load that the confirmation campaign runs: native against stable Tokio, each tuned. At most five arms a side, frozen here before the first run, three to five rounds, on the same machine, processors and loads as the confirmation.

| Load | Native | Tokio |
| --- | --- | --- |
| `mcp-long`, `combined` | `balanced`, `mixed-compute`, short turns with a shared and with a private newest-task slot, `mixed-compute` with four workers for `Cpu` tasks and computing calls classed so | `event_interval=7`, alone, with a busy-event cap, with `block_in_place`, with a pool of four compute workers, and with the cap and the pool |
| `a2a-live` | `balanced`, `io-responsive`, short turns with a shared and with a private newest-task slot | default, `event_interval=7`, the cap, both, and `event_interval=7` with `global_queue_interval=7` |

**The choice, fixed before the run.** For each load family and side: of the arms whose rows all validated and whose CPU a request is within 1.03 times the side's lowest, the one with the lowest geometric mean of every operation's p50 and p99 over both rates, each taken as a ratio to the side's first arm in the table. A screen is not a result and no figure from it is reported as one.

**Rates.** `mcp-long` 30k and 40k, `a2a-live` 50k and 100k, `combined` 50k and 75k. The upper rates of the two computing loads are lower than the default comparisons' 60k and 100k, which were beyond capacity for every server on version 4; 40k and 75k were then checked to be delivered in full, on native's default and Tokio's, before the screen ran. The confirmation uses the same rates.

`screen.sh declare DIR` runs each arm once and `declare.py` writes `arms.json` from what each said, committed before the screen.

## The choice

[`pick.py`](pick.py) applies the rule to [`rows.tsv`](rows.tsv), three rounds of 2026-12-29, 174 rows, every one validated and every load delivered in full.

| Load | Native | Tokio |
| --- | --- | --- |
| `mcp-long` | `mixed-compute` | `event_interval=7` with `block_in_place` |
| `a2a-live` | short turns, shared newest-task slot | `event_interval=7`, `global_queue_interval=7` |
| `combined` | short turns, shared newest-task slot | `event_interval=7` with `block_in_place` |

`screen.sh confirm DIR` then runs these six, ten rounds, into `confirm.tsv`.

One row of the screen, `short-shared` at `combined` 75k in round 3, answered more than it was offered, a rule added after the run (below). `pick.py` leaves it out and says so; the choice is the same.

## Confirmation: tuned native against tuned stable Tokio

2026-12-29, ten rounds of the six chosen arms, 120 rows, every one validated; same revisions and binary as the screen (turul-rt `4843717`, `turul-http` `b452cee`, workload version 4). [`confirm.tsv`](confirm.tsv) holds the rows and [`report.py`](report.py) prints every figure below from them.

| Case | Native arm / Tokio arm | Pass | Fail | Inconclusive |
| --- | --- | --- | --- | --- |
| `mcp-long` 30k | `mixed-compute` / `block_in_place` | 5 | 0 | 8 |
| `mcp-long` 40k | `mixed-compute` / `block_in_place` | 8 | 1 | 4 |
| `combined` 50k | short turns / `block_in_place` | 16 | 1 | 6 |
| `combined` 75k | short turns / `block_in_place` | not compared | | |
| `a2a-live` 50k | short turns / `global_queue_interval=7` | 7 | 5 | 3 |
| `a2a-live` 100k | short turns / `global_queue_interval=7` | 5 | 1 | 9 |

- **Computing loads: some measures ahead, few behind, many not settled.** An inconclusive measure is no finding either way; it does not show the two as equal. Native's p99 is 15 to 25 in a hundred lower for stream, progress, list and computing calls at `combined` 50k, and for computing calls at `mcp-long` 40k. It fails control p50 at `mcp-long` 40k (1.12) and send p50 at `combined` 50k (1.17). The large margins native showed against Tokio's defaults are not there against `block_in_place`.
- **`a2a-live`: native is behind.** At 50k its p99 is 45 to 87 in a hundred higher for send, poll, control and stream. At 100k the one failure is poll p50 (1.19) and most tails are inconclusive.
- **Held-stream events arrive sooner on native at the median**, at about a tenth of Tokio's time on the `a2a-live` and `combined` 50k cases.
- **CPU a request is the same**, within 2 in a hundred.
- **The cause of that stall, found the same day, is at the start of the load, not in scheduling.** Both backends listen with a queue of 128 connections and the loads open over a thousand at once, so Linux drops 1,000 to 1,400 attempts a run on either backend and retries them after 1 s and then 2 s. In a run reproduced with every request's record kept (1 of 60), the second retry outlasted the 2 s warm-up, and the requests held back were sent inside the window on top of the offered rate: list requests were late until the backlog was gone, and streamed and computing requests were slow while it lasted. The scorer now refuses a row that answered more than 1.02 times its offered rate. That native short turns was the arm both times is two events, not a finding.
- **`combined` 75k is not compared.** In round 9 native answered 2 in a hundred more requests than the rest of the rounds and its control p99 was 48 ms against about 1.5 ms: it stalled once and caught up inside the window. The scorer refuses unequal work, and no round is dropped after the fact.
- **ADR-001's qualification is not met.** No load family passes every measure.

What each side needed: Tokio's computing arm changes application code (`block_in_place` around computing calls); native's computing arms are settings only.

The rows here were measured with 2 s of warm-up. The scripts now warm up for 4 s, so that connection attempts dropped at the start of a load are retried before the measured window.
