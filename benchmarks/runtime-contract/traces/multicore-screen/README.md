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

## Held streams: delivery and from due

p99 in microseconds, `a2a-live`, from the same rows. **Delivery** is from production to receipt; **from due** is from when the event's timer was to fire to receipt, which is what ADR-001 judges a scheduled event by. Most of the second is the producer running late, on both backends.

| Cores | Native delivery | Tokio delivery | Native from due | Tokio from due | Tuned native from due | Tuned Tokio from due |
| --- | --- | --- | --- | --- | --- | --- |
| 2 | 108 | 19 | 1,540 | 1,523 | 1,553 | 1,293 |
| 4 | 83 | 23 | 933 | 1,520 | 988 | 1,576 |
| 6 | 34 | 52 | 738 | 1,663 | 831 | 1,714 |
| 8 | 110 | 138 | 867 | 1,954 | 729 | 1,780 |
| 12 | 290 | 124 | 1,877 | 2,420 | 1,013 | 1,879 |

## The windows were short

`DURATION=6 WARM=4` measures 1.5 s of HTTP requests (the last half second is left out too), and 4 s of held streams, whose generator warms up for 2 s of its own. At 500 control requests a second a p99 rests on about 8 of 750. Read these as a screen for large differences only.

## Unrestricted: no affinity, worker count or processor limit

[`unrestricted.sh`](unrestricted.sh), rows in [`unrestricted.tsv`](unrestricted.tsv): 2026-12-30, 12:26 to 12:40, turul-rt `88eb332`, `turul-http` `6f56107`, three rounds. **Every row is contended:** the load generator shares all 24 logical processors with the server. Every server started 24 workers, and every row is validated and delivered at the offered rate. "Cores" is processor time over wall time, in logical processors; which physical cores were used was not recorded.

| Load | Server | Cores | CPU us a request | Control p99 us |
| --- | --- | --- | --- | --- |
| `mcp-long` 32,000 | native | 3.46 | 106.7 | 1,379 |
| | native, `mixed-compute` | 3.56 | 109.8 | 130 |
| | Tokio | 3.41 | 105.1 | 7,949 |
| | Tokio, tuned | 3.34 | 102.9 | 217 |
| `mcp-long` 96,000 | native | 8.79 | 91.2 | 1,510 |
| | native, `mixed-compute` | 8.92 | 92.5 | 610 |
| | Tokio | 8.58 | 89.0 | 10,909 |
| | Tokio, tuned | 8.80 | 91.3 | 690 |
| `a2a-live` 80,000 | native | 2.53 | 31.4 | 115 |
| | native, `io-responsive` | 2.62 | 32.6 | 118 |
| | native, tuned | 2.64 | 32.8 | 113 |
| | Tokio | 2.29 | 28.5 | 115 |
| | Tokio, tuned | 2.33 | 29.0 | 110 |
| `a2a-live` 240,000 | native | 5.59 | 23.2 | 472 |
| | native, `io-responsive` | 5.72 | 23.8 | 351 |
| | native, tuned | 5.66 | 23.5 | 430 |
| | Tokio | 5.14 | 21.4 | 365 |
| | Tokio, tuned | 5.22 | 21.7 | 386 |

- For `mcp-long` the named profile is the tuned native setting, so there is one arm for both.
- Native uses more CPU a request than Tokio in every arrangement, 1 to 13 in a hundred.
- On `mcp-long` tuned native's control p99 is below tuned Tokio's; on `a2a-live` the two are level or close.
- Against one worker a core on the same loads, 24 workers use more CPU a request (`mcp-long` 32,000: 103 to 110 us against 78 at four cores).
