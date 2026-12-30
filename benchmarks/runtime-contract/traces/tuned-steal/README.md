# Tuned native against tuned stable Tokio, stealing one task and half

**Not scorable under the current rules:** these runs measured 3.5 s, under the 8 s a comparison now needs, so `report.py` refuses the rows. The figures are what was reported then. The comparisons that stand are in [`three-comparisons`](../three-comparisons/README.md).

[`run.sh`](run.sh) runs it on the Linux machine, four workers, ten paired rounds; [`arms.json`](arms.json) declared before the run what each arm is; [`rows.tsv`](rows.tsv) holds the 180 rows. 2026-12-30, 06:54 to 07:31, turul-rt `718b440`, `turul-http` `f49254a`, workload version 4. `python3 ../../score.py rows.tsv -- ARM BASELINE` scores a pair (scoring rules 3).

| Load | Native | Tokio (chosen by the [screen](../tuned-screen/README.md)) |
| --- | --- | --- |
| `mcp-long` | `mixed-compute` | event interval 7 with `block_in_place` |
| `a2a-live` | short turns, shared newest-task slot | event interval 7, global queue interval 7 |
| `combined` | short turns, shared newest-task slot | event interval 7 with `block_in_place` |

The arms are the strongest the screen found among those it tried, not proven best.

## Pass, fail and inconclusive

Inconclusive is no finding, not equality.

| Case | One against Tokio | Half against Tokio | Half against one |
| --- | --- | --- | --- |
| `mcp-long` 30k | 10 / 1 / 2 | 11 / 0 / 2 | 8 / 0 / 5 |
| `mcp-long` 40k | 10 / 1 / 2 | 10 / 1 / 2 | 2 / 2 / 9 |
| `a2a-live` 50k | 7 / 6 / 2 | 6 / 4 / 5 | 8 / 0 / 7 |
| `a2a-live` 100k | 8 / 1 / 6 | 5 / 2 / 8 | 5 / 0 / 10 |
| `combined` 50k | 12 / 2 / 9 | 12 / 0 / 11 | 11 / 1 / 11 |
| `combined` 75k | 20 / 1 / 2 | 11 / 1 / 11 | 6 / 4 / 13 |

- **Half stealing does not improve the tuned profiles.** It adds no win on any case. It fails progress p50 at `combined` 50k (1.14), control and progress p50 at `mcp-long` 40k (1.14, 1.12), and stream, progress, live-event and release p50 at `combined` 75k (1.17 to 1.32).
- **`a2a-live`: native is behind.** At 50k both settings fail send, poll, control and stream p99 (1.35 to 1.82 times Tokio's); at 100k stream p99 fails (1.13, 1.20). Live events arrive sooner on native.
- **Computing loads: mostly ahead or unsettled, with some failures.** Failures: `mcp-long` release p99 (1.62, one, 30k) and control p50 (1.11, 1.27 at 40k); `combined` send and poll p50 (one, 50k) and live-event p99 at 75k (1.31, 1.35).
- **CPU a request** is within 2 in a hundred between all three arms of every case.
- ADR-001's qualification is not met. Not independently checked.
