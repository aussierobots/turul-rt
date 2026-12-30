# How native shares work, against stealing half and lending

**Not scorable under the current rules:** these runs measured 3.5 s, under the 8 s a comparison now needs, so `report.py` refuses the rows. The figures are what was reported then. The comparisons that stand are in [`three-comparisons`](../three-comparisons/README.md).

A scheduler experiment, not a qualification: neither Tokio arm is the strongest tested stable Tokio. Five arms on the Linux machine, four workers, ten paired rounds: native with no setting, native stealing half a queue, the `owned-lending` scheduler, Tokio's defaults and Tokio with an event interval of 7. [`run.sh`](run.sh) runs the four loads, [`stream.py`](stream.py) the streamed replies, [`arms.json`](arms.json) declared before the run what each server is. Rows are in [`rows.tsv`](rows.tsv) (200, every one validated) and [`stream.tsv`](stream.tsv) (100).

## What was measured

2026-12-29, workload version 4, turul-rt `08a1642`, `turul-http` `0804ea7`, loads within capacity. `python3 report.py` prints the medians and the streamed replies; `python3 ../../score.py rows.tsv -- ARM BASELINE` scores a pair.

## Scored

Pass, fail and inconclusive over the four loads. Inconclusive is no finding, not equality.

| Arm | against Tokio's defaults | against Tokio, event interval 7 | against native's default |
| --- | --- | --- | --- |
| native | 43 / 10 / 13 | 42 / 16 / 8 | |
| steal half | 44 / 7 / 15 | 42 / 15 / 9 | 26 / 2 / 38 |
| `owned-lending` | 41 / 18 / 7 | 38 / 24 / 4 | 22 / 20 / 24 |

- **Stealing half** against native's default is mostly inconclusive on these loads, which is no finding either way. It failed `a2a-live` 100k streams (p50 1.12) and `mcp-long` list p99 (1.14), and won `poll` p50 at `a2a-live` 100k and `send` and `poll` p50 at `combined` 50k.
- **`owned-lending`** loses about as much as it wins against native's default: control p99 up to 2.6 times and `send` p99 up to 2.1 times on `a2a-live`, computing-call p99 1.77 times on `combined`; better live-event p99 on `a2a-live` and 2 to 4 in a hundred less CPU at the median.
- Against Tokio, every native arm keeps the large p99 wins on `mcp-long` and `combined` and keeps failures on `a2a-live`. Qualification is not met.

## Streamed replies

Not scored: the load is not one the scorer knows. Medians of ten runs, CPU in microseconds a request.

| Offered | Arm | Served/s | CPU | p50 us | p99 us |
| --- | --- | --- | --- | --- | --- |
| 18,600 | native | 18,596 | 96.5 | 452 | 1,175 |
| | steal half | 18,596 | 88.2 | 472 | 1,004 |
| | `owned-lending` | 18,594 | 82.8 | 492 | 954 |
| | Tokio default | 18,595 | 85.3 | 447 | 954 |
| 27,800 | native | 27,422 | 137.8 | 53,344 | 108,234 |
| | steal half | 27,794 | 95.8 | 912 | 2,245 |
| | `owned-lending` | 27,793 | 85.4 | 852 | 2,054 |
| | Tokio default | 27,794 | 102.5 | 944 | 2,111 |

At 27,800 native's default falls behind in all ten rounds, and stealing half and `owned-lending` are both lower than it in CPU, p50 and p99 in all ten. At 18,600 both have lower CPU and p99 and a higher p50. That stealing one task at a time makes workers park and wake is a likely cause, not a proven one. Not independently checked.

## Connections lost as a load starts

[`load-start.tsv`](load-start.tsv): the `short-shared` settings, five rounds of each load, `TcpExtListenDrops` counted around each run.

| turul-rt | Listener backlog | Runs | Listen drops | Refused rows | Rows over 1.02 of offered |
| --- | --- | --- | --- | --- | --- |
| `b4ca825` | 128 | 20 | 21,403 | 0 | 0 |
| `08a1642` | 1024 | 20 | 0 | 0 | 0 |

With four seconds of warm-up the drops at 128 did not reach the measured window.
