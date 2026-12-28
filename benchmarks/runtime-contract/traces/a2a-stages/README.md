# Where a slow A2A poll loses its time

> **Stream and progress figures from the agent loads are withdrawn** (2026-12-28). The `stream` load (`a2a`,
> `a2a-live`, `combined`) and the `progress` load (`mcp-long`, `combined`) called a method that does not stream, and
> measured a one-event error reply counted as a success. Held events (`live`, `ticks`) and the runtime's own harness are
> not affected. **Everything else from these loads is provisional**, advantages included, until confirmed on corrected
> ones: arms were given the same requests, but of a load without that streaming work
> ([detail](../../../../docs/plans/performance-investigation.md)).

`a2a-live-100k` on the Linux machine, server on four CPUs under a mask (no worker pinned), six rounds. Beside the usual
load a sampled client sends about 500 polls a second on 16 connections of its own, each marked by a header, and the
harness stamps the wake, the read, the handler and the write of those connections only: 18,000 samples a server.
`slots` is `worker-local-slots` with `tasks:7`, `slots-busy32` adds 32 busy events, `tokio-e7` is Tokio looking every
seven tasks. turul-rt 4c65f51; turul-http 20d4727 with [`patch.py`](patch.py). [`build.sh`](build.sh),
[`run.py`](run.py), [`stage.py`](stage.py) (its output is [`stages.txt`](stages.txt)) and
[`medians.py`](medians.py) ([`medians.md`](medians.md), from [`rows.tsv`](rows.tsv)). No request failed.

In µs: each stage's p99, then how much longer it takes in the slowest 1% of requests than in the median ones (means).

| Stage | `slots` | `slots-busy32` | `tokio-e7` |
|---|---:|---:|---:|
| Sent by the client to the server's task woken | 61, +298 | 54, +216 | 57, +40 |
| Woken to read | 288, +530 | 174, +322 | 109, +152 |
| Read to handler | 5, +105 | 5, +2 | 3, +0 |
| Handler | 5, +0 | 5, +1 | 2, +0 |
| Handler to written | 6, +0 | 5, +0 | 6, +0 |
| Written to read by the client | 5, +1 | 5, +0 | 6, +1 |
| Whole sampled request, p99 | 402 | 237 | 145 |

## Found

- The response side costs the same on all three. The write is 4 µs after the handler at the median, no write found the
  socket full, and no request changed thread between its read and its write.
- A slow request loses its time before the server reads it: first until the socket is seen to be ready, then until the
  task is polled. The first has about the same p99 on all three and a far tail that Tokio mostly lacks. The second is
  native's larger difference at p99.
- On uncapped `slots`, 11 of the 180 slowest requests were also off their CPU for over 100 µs between read and write,
  against 2 (`slots-busy32`) and none (`tokio-e7`).
- The event cap shortens both waits and closes most of the gap in the load's p99 here: against `tokio-e7`, poll falls
  from 1.68 to 1.10 times and send from 1.60 to 1.04. Control stays at 1.47.
- No scheduler change follows yet. Not known: whether another worker was idle while the woken task waited. That decides
  whether a change to stealing or waking could help, and is the next thing to measure.

## Limits

- The sampled connections are lightly used. Their p99 on the unprobed server (304, 266 and 127 µs) is well below the
  load generator's for polls in the same runs (622, 404 and 365), so the stages cover part of the load's latency.
- The first stage includes the client's write and delivery over loopback, the last the client thread waking.
- The probe moved the load's p99 by -12% to +9% ([`medians.md`](medians.md)): mostly up on native and down on Tokio, so
  the stages make native look somewhat further behind than it is.
- Percentiles of separate stages do not add up to a request's.

Raw data, compressed: `a2a-stages-2026-12-27/raw.tar.zst` in the evidence folder of the Linux machine, with one copy,
SHA-256 `b1d5b4fe79ebc633dbd224fc05a81c5412142bb9290000281bb0137a8f9a0bcc`.
