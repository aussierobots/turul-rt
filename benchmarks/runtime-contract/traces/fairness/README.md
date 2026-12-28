# Native and Tokio with computing on the serving workers, and on workers of its own

> **Stream and progress figures from the agent loads are withdrawn** (2026-12-28). The `stream` load (`a2a`,
> `a2a-live`, `combined`) and the `progress` load (`mcp-long`, `combined`) called a method that does not stream, and
> measured a one-event error reply counted as a success. Held events (`live`, `ticks`) and the runtime's own harness are
> not affected. **Everything else from these loads is provisional**, advantages included, until confirmed on corrected
> ones: arms were given the same requests, but of a load without that streaming work
> ([detail](../../../../docs/plans/performance-investigation.md)).

2026-12-27. The Linux machine, server on four CPUs under a mask (no worker pinned), load on the other die, eight rounds
with the server order rotating, one offered rate a case. turul-rt `bee4a18`, turul-http `8119498`.
[`setup.sh`](setup.sh), [`run.sh`](run.sh), [`rows.tsv`](rows.tsv), [`report.py`](report.py) (its output is
[`report.txt`](report.txt)). No request failed, was stranded or leaked, and every offered rate was met.

- `native`: `worker-local-slots`, `tasks:7`, 32 busy events. `tokio`: `event_interval` 7; `tokio-cap` adds 32 busy
  events. `-default`: as it comes.
- `-pool`: the same, with computing calls run on a second runtime of two workers, built the same way for both.
- `a2a-live-notool-100k`: `a2a-live-100k` without its computing calls.

## Found

p99, native's tuned setting over the best stable Tokio arrangement measured for that case. Below 1, native is faster.

| Case | Best Tokio here | Control | Poll or call | Measures: pass / fail / inconclusive |
|---|---|---:|---:|---:|
| `mcp-long-60k` | own computing workers | 0.55 | 0.35 | 9/0/4 |
| `combined-100k` | own computing workers | 0.50 | 0.56 (call 0.31) | 21/0/0 |
| `a2a-live-100k` | shared, `event_interval` 7 | 1.48 | 1.25 | 4/6/3 |

- **MCP and the combined load:** native with computing on its serving workers is ahead of Tokio with computing workers of
  its own. Its long computing calls are no slower (`tool_p99` 9.2 and 4.8 ms against 10.1 and 7.0 ms).
- **A2A:** native is behind. Giving computing its own workers helps neither runtime here, and hurts Tokio's control p99
  from 222 to 828 µs, so the pool-against-pool ratios of this case (0.40 to 0.55) flatter native and are not the
  comparison to quote.
- **A2A without computing calls:** native is still behind tuned Tokio (control 1.32, stream 1.30, poll 1.09 and not
  distinguishable). The computing calls add to the gap and are not all of it.
- **As they come:** native's default over default Tokio passes, fails and leaves open 13/0/0 on MCP, 14/4/3 on the
  combined load and 4/7/2 on A2A. Against Tokio with computing workers of its own it is 9/3/1, 13/6/2 and 11/2/0.
- CPU a request is 0.99 to 1.05 times Tokio's.

## Four computing workers for Tokio

An older three-run screen with four computing workers did better for stably tuned Tokio and showed no lead of native,
so eight more rounds ran at once after the first run, same revisions and binaries: [`run4.sh`](run4.sh),
[`rows-pool4.tsv`](rows-pool4.tsv), `report.py rows-pool4.tsv` (its output is [`report-pool4.txt`](report-pool4.txt)).

p99, native's tuned setting (computing on its serving workers) over Tokio with four computing workers:

| Case | Control | Poll or call | Measures: pass / fail / inconclusive |
|---|---:|---:|---:|
| `mcp-long-60k` | 0.57 | call 0.40 | 9/1/3 |
| `combined-100k` | 0.54 | 0.60 (call 0.34) | 16/0/5 |

Four workers do better for Tokio than two, and native stays ahead. The failing measure is `notify` p50 on `mcp-long`,
1.17 times Tokio's (1.21 with the busy-event cap).

## Limits

One machine, one mask, one offered rate a case, and one size of computing pool in the first run (two workers); four is in
the check below, and no other size was tried. The servers are
`turul-http`'s harness, not either framework. Why a pool costs Tokio so much on A2A was not looked into.

Raw data: `fairness-2026-12-27/raw.tar.zst` and `raw-pool4.tar.zst` in the evidence folder of the Linux machine, with one copy,
SHA-256 `b98dfc66581f669ee4feb3b4938e0e550a760b0054afa42de70b8b19e4058599` and
`f77a6b1b797ea412bef21791d093724f0f50b3e47d52fa40c2c375a51eb4ba5e`.
