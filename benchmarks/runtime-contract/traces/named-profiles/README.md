# The named profiles against tuned Tokio

Native selected as an application selects it, by profile name and nothing else, against the stable Tokio arrangements
that the [qualification](../qualification/README.md) screen chose for each workload. Written before any run.

Ten rounds of fresh runs on the Linux machine, four workers, server on four CPUs (unpinned), [`run.sh`](run.sh).
Pinned workers are not run. Loads: `mcp-long` at 30,000 and 60,000 requests a second, `a2a-live` and `combined` at
50,000 and 100,000. The Tokio arrangements were chosen at an earlier revision and are not screened again.

| Profile | Compared with | Workloads |
| --- | --- | --- |
| `balanced` | Tokio default; `tokio-e7` on `a2a-live`, `tokio-e7-inplace` on the others | all three |
| `mixed-compute` | `tokio-e7-inplace` and `tokio-e7-cap-pool` | `mcp-long`, `combined` |
| `io-responsive` | `tokio-e7` | `a2a-live` |

Measures and limits are those of ADR-001 as [`score.py`](../../score.py) applies them, the win measure `control` p99:
a profile qualifies on a load where every measure passes and that one is at least 5% better over its whole interval.
Scored by [`report.py`](report.py).
