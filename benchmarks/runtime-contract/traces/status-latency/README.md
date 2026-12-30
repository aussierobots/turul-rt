# Where the status request waits beside streams

A screen: five paired rounds of native and Tokio settings, uninstrumented, four workers on the Linux machine, `WARM=4 DURATION=13` (8.5 s of HTTP requests measured). turul-rt `c492c69`, `turul-http` `5f816ab`, 2026-12-30, every row validated. [`run.sh`](run.sh) runs it; rows in [`rows.tsv`](rows.tsv), unscored. A build of another program was running for about 10 s of the run. Not independently checked.

Medians, microseconds; CPU a request. **native, short turns** changes `TURN=tasks:7` only; **tuned** also sets `BUSY_EVENTS=32` and the shared newest-task slot.

| Load | Arm | Control p99 | Against native, paired (range) | CPU | Progress or stream p99 |
| --- | --- | --- | --- | --- | --- |
| `mcp-stream` 19,000 | native | 244 | 1 | 51 | 684 |
| | native, short turns | 64 | 0.26 (0.24 to 0.31) | 54 | 699 |
| | native tuned | 58 | 0.24 (0.23 to 1.03) | 54 | 700 |
| | Tokio | 129 | 0.53 (0.47 to 0.56) | 51 | 540 |
| | Tokio tuned | 60 | 0.25 (0.22 to 2.71) | 53 | 572 |
| `a2a-live` 50,000 | native | 168 | 1 | 27 | 366 |
| | native, short turns | 199 | 0.96 (0.93 to 1.41) | 27 | 646 |
| | native tuned | 130 | 0.67 (0.57 to 0.85) | 27 | 760 |
| | Tokio | 104 | 0.59 (0.47 to 0.74) | 26 | 307 |
| | Tokio tuned | 95 | 0.54 (0.49 to 0.61) | 27 | 353 |

- **`mcp-stream`:** shortening the turn alone removes the gap, so the status request was waiting for a busy worker to look at its sockets, before it was read, dispatched or classified. A control class cannot shorten that wait.
- **`a2a-live`:** the turn alone does not help, and raises stream p99. Tuned native is still behind both Tokio arms on control p99; where the rest of that wait is was not measured here.
- Held events, from due to receipt: native 846, tuned native 851, Tokio 1,596, tuned Tokio 1,677 (their generator warmed up for 2 s).

## Where a status request waits on `a2a-live`, stage by stage

2026-12-30, turul-rt `f11dbe7`, `turul-http` `e80d2bc`, five rounds, `a2a-live` 50,000 on four CPUs, control requests from a client that stamps each with its send time. Each server ran untouched and with a server-side probe. [`stage.py`](stage.py) runs it and [`stage_an.py`](stage_an.py) prints the figures; [`probe.patch`](probe.patch) goes on top of `probe.rs` from [`queue-wait`](../queue-wait/turul-rt-8a651bd.patch). Raw rows are archived outside the repository (`2026-12-30-a2a-stages.tar.zst`, sha256 `9f539a5b`…, two copies). Not independently checked.

Control p99, microseconds:

| | Native | Native tuned | Tokio tuned |
| --- | --- | --- | --- |
| Untouched (range over rounds) | 187 (174 to 210) | 109 (99 to 113) | 92 (90 to 93) |
| With the probe | 208 | 157 | 101 |

Median stage of the requests near each server's own p99, with the probe:

| Stage | Native | Native tuned | Tokio tuned |
| --- | --- | --- | --- |
| Sent to a thread's `epoll_wait` returning with it | 148 | 33 | 18 |
| Woken task waiting to be polled | 49 | 94 | 71 |
| Read, handled, written and received | 10 | 10 | 10 |

- **Native's default** waits mostly in the socket, for a busy worker to look. Short turns remove most of that, and raise stream p99.
- **Tuned native** is about 17 µs behind tuned Tokio untouched, spread over the socket wait and the run queue. The handler and the write are the same on all three.
- **No change made.** The remaining difference is smaller than the probe's own effect on tuned native (44%), so these figures do not say what to change, and nothing seen here would shorten the wait without the shorter turns that cost stream p99.
