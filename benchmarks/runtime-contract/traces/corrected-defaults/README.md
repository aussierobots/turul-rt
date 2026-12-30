# Comparisons with Tokio's defaults, on loads that stream

**Not scorable under the current rules:** these runs measured 3.5 s, under the 8 s a comparison now needs, so `report.py` refuses the rows. The figures are what was reported then. The comparisons that stand are in [`three-comparisons`](../three-comparisons/README.md).

The first two of the three comparisons of ADR-001: native's default against Tokio's defaults, and native's profile for a workload against Tokio's defaults. The third, both tuned, is a campaign of its own. Ten paired rounds on the Linux machine, four workers, the server held to four processors with its threads free to move among them. [`run.sh`](run.sh) runs it, [`arms.json`](arms.json) declared before it ran what each server is, and [`rows.tsv`](rows.tsv) holds the rows.

## What was measured

2026-12-29, workload version 4, turul-rt `4843717`, `turul-http` `b452cee`, one binary for every server. 180 rows, every one validated.

**Two of the six cases were beyond capacity and are not compared.** At `mcp-long` 60k and `combined` 100k every server, Tokio included, used all four processors and delivered only 39 to 71 in a hundred of its slowest load. The scorer refuses them, and the figures below are of the other four cases. Version 4 puts more computing into those loads than version 3 did.

## Within capacity

Pass, fail and inconclusive by the limits of ADR-001, over every p50, p99 and CPU a request of the cases named.

| Comparison | Cases | Pass | Fail | Inconclusive |
| --- | --- | --- | --- | --- |
| `balanced` (native's default) against Tokio's defaults | the four | 45 | 9 | 12 |
| `mixed-compute` against Tokio's defaults | `mcp-long` 30k, `combined` 50k | 35 | 0 | 1 |
| `io-responsive` against Tokio's defaults | `a2a-live` 50k, 100k | 14 | 12 | 4 |

Median p99 in microseconds:

| Case | Server | Control | Call or poll | Stream or progress | Held-stream event | Computing call |
| --- | --- | --- | --- | --- | --- | --- |
| `mcp-long` 30k | `balanced` | 1524 | 1565 | 2365 | | 8260 |
| | `mixed-compute` | 721 | 982 | 1657 | | 8318 |
| | Tokio default | 9069 | 9212 | 13810 | | 9633 |
| `combined` 50k | `balanced` | 1011 | 1078 (poll) | 1767 | 1648 | 3161 |
| | `mixed-compute` | 816 | 1050 (poll) | 2505 | 1984 | 3943 |
| | Tokio default | 9106 | 8931 (poll) | 13560 | 11206 | 15235 |
| `a2a-live` 50k | `balanced` | 168 | 246 | 346 | 872 | 1624 |
| | `io-responsive` | 165 | 291 | 756 | 899 | 1724 |
| | Tokio default | 106 | 182 | 308 | 1599 | 1559 |
| `a2a-live` 100k | `balanced` | 411 | 543 | 711 | 884 | 1823 |
| | `io-responsive` | 335 | 484 | 878 | 1143 | 1920 |
| | Tokio default | 267 | 429 | 680 | 1612 | 1784 |

So: where computation and responsive calls share the workers, native's tail is a fraction of Tokio's defaults, and `mixed-compute` fails nothing. On `a2a-live`, which computes little, native's control, send and poll tails are behind, held-stream events arrive sooner, and `io-responsive` does not improve on the default. The cancellation figure here is `release`.

## Beyond capacity

Not a comparison at a fixed rate, and reported as seen: with the four processors full, Tokio's defaults kept control calls at 12 to 22 ms at p99, `balanced` at 45 to 500 ms and `mixed-compute` at 122 to 729 ms. Native degrades worse than Tokio past capacity on these loads.

The rows here were measured with 2 s of warm-up. The scripts now warm up for 4 s, so that connection attempts dropped at the start of a load are retried before the measured window.
