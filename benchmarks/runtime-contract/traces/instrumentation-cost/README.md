# What the executor's counters cost

Native with `counters` against native without, the same revisions and load: ten paired rounds on the Linux machine, four workers, 2026-12-30, 11:51 to 12:00, turul-rt `5d4672f`, `turul-http` `7be6838`, every row validated. [`run.sh`](run.sh) runs it and `python3 report.py` prints the ratios from [`rows.tsv`](rows.tsv). These are paired ratios taken here, not scored: `score.py` refuses the rows of a counted build.

Counted over uncounted, median of the ten pairs:

| Load | CPU a request | Progress p50 / p99 | Control p50 / p99 | Call p50 / p99 |
| --- | --- | --- | --- | --- |
| `mcp-stream` 19,000 | 1.001 | 1.006 / 1.034 | 1.000 / 0.984 | |
| `mcp-long` 30,000 | 1.001 | 1.012 / 1.046 | 1.210 / 1.020 | 1.008 / 0.992 |

- **No CPU cost measured:** within 1 in a thousand on both loads, every pair within 1 in a hundred.
- Control p50 at `mcp-long` was higher counted in 9 pairs of 10 (median 1.21, on values near 60 us); progress p99 on streams in 9 of 10 (1.03). The other latencies show no consistent direction.
- **Tracing was not measured:** there is no tracing build to turn on.
- A first run of the same ten rounds, [`disturbed-rows.tsv`](disturbed-rows.tsv), had stalls on both builds in its first rounds, from something else using the machine; it is kept and not used.

Only the uncounted build qualifies anything. Not independently checked.
