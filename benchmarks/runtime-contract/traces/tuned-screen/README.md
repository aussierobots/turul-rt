# Screen of tuned arms, both sides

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
