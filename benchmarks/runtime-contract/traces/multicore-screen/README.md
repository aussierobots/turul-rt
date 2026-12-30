# From one physical core to twelve

A screen, not a confirmation: three rounds of 6 s at each point, to show where the two backends part as cores are added. [`run.sh`](run.sh) runs it, `python3 report.py` prints the medians from [`rows.tsv`](rows.tsv). 2026-12-30, 12:00 to 12:26, turul-rt `5d4672f`, `turul-http` `7be6838`, workload version 4. Not scored and not independently checked.

## The machine

AMD Ryzen 9 9900X: 12 physical cores, 24 logical processors, two L3 caches (cores 0 to 5 and 6 to 11); processor `n + 12` is the SMT sibling of `n`. A server of `N` cores has one worker on the first processor of each of cores 0 to `N-1`, their siblings idle, so it crosses to the second L3 above six.

| Server cores | Load generator | |
| --- | --- | --- |
| 1 to 6 | cores 6 to 11, both siblings | own cores |
| 8 | cores 8 to 11, both siblings | own cores, a third fewer |
| 12 | the siblings of the server's cores | **contended: the machine cannot give both enough cores** |

## Medians

Control p99 in microseconds; CPU in microseconds a request. Offered: `mcp-long` 8,000 and `a2a-live` 20,000 a core. Every cell is delivered at the offered rate.

| Load | Cores | Native | Native tuned | Tokio | Tokio tuned |
| --- | --- | --- | --- | --- | --- |
| `a2a-live` control p99 | 1 | 4,477 | 3,737 | 3,230 | 5,476 |
| | 2 | 1,193 | 768 | 403 | 250 |
| | 4 | 291 | 177 | 210 | 124 |
| | 6 | 279 | 158 | 195 | 143 |
| | 8 | 688 | 275 | 1,291 | 508 |
| | 12 | 1,221 | 421 | 2,047 | 1,257 |
| `mcp-long` control p99 | 2 | 8,288 | 2,563 | 8,588 | 1,810 |
| | 4 | 1,566 | 881 | 9,363 | 879 |
| | 6 | 1,532 | 631 | 11,921 | 680 |
| | 8 | 2,057 | 870 | 13,334 | 1,520 |
| | 12 | 3,588 | 1,187 | 12,607 | 3,008 |

- **CPU a request is alike** at every point, within about 1 in 10, and falls as cores and load are added together.
- **Up to six cores** tuned Tokio's control p99 is lower than tuned native's on `a2a-live`, and level with it on `mcp-long` at four and six.
- **At eight and twelve cores** tuned native's control p99 is lower than tuned Tokio's on both loads. Both cross the second L3 there, and at twelve the load shares the cores.
- At one core the server uses the whole core on `a2a-live`. **`mcp-long` at one core was not measured**: the harness failed to summarise all 12 runs, probably because the computing calls alone fill the core.
- This is one rate a core, not capacity, so it gives no scaling efficiency of throughput.
