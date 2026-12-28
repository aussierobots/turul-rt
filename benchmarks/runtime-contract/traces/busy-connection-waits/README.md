# Why a connection that was just used waits longer

> **Stream and progress figures from the agent loads are withdrawn** (2026-12-28). The `stream` load (`a2a`,
> `a2a-live`, `combined`) and the `progress` load (`mcp-long`, `combined`) called a method that does not stream, and
> measured a one-event error reply counted as a success. Held events (`live`, `ticks`) and the runtime's own harness are
> not affected. **Everything else from these loads is provisional**, advantages included, until confirmed on corrected
> ones: arms were given the same requests, but of a load without that streaming work
> ([detail](../../../../docs/plans/performance-investigation.md)).

2026-12-28, Linux, server on four CPUs, load generator on twelve others; turul-rt `251138a`, turul-http `c5c2bf7`,
hyper 1.13.1. It follows the [overload study](../overload/README.md), where `mcp-long` at 100,000 requests a second
gave a control median of 859 ms on 4 connections against 57 µs on 64, both offered 500 requests a second.

## Answer

The difference is not between connections but between a connection used a few milliseconds ago and one left longer.

1. A handler reads its request body. hyper's body channel wakes the connection task to ask for it, and that task is
   the one already running, so it is woken during its own poll.
2. A task woken during its own poll goes to the back of its worker's queue, on either runtime.
3. Past capacity that queue takes milliseconds to drain, including computations of about 7.6 ms that do not yield.
4. A connection whose next request arrives before then finds its task still queued, and the request waits with it. A
   connection left longer has a parked task, which a socket event puts in the worker's next-task slot, ahead of the
   queue.

At 500 requests a second, 4 connections each send every 8 ms and are caught by step 4; 64 send every 128 ms and are
not. The load generator then adds its own wait: once a reply takes more than 8 ms on average, 4 connections cannot
keep up with 500 a second and requests queue before they are sent.

This is an effect of the HTTP layer and the scheduler together. No connection is starved, and nothing was found wrong
in the reactor, the worker queues or a single long poll of a connection.

## What was ruled out

[`split.py`](split.py) separates each request into the wait in the generator (due to sent) and the time served (sent
to reply), and adds a probe on 4 connections offered only 50 a second. Two runs of each, at 100,000 requests a second
([`probe-placement.jsonl`](probe-placement.jsonl)); medians, lowest to highest of the two.

| Server | Probes on | 4 connections, 500/s: served | waited in the generator | 64 connections, 500/s: served | 4 connections, 50/s: served |
| --- | --- | --- | --- | --- | --- |
| native slots `adaptive:50` | the generator's CPUs | 6.9–16.3 ms | 0.92–2.7 s | 50–58 µs | 50–62 µs |
| native slots `adaptive:50` | CPUs of their own | 7.1–14.0 ms | 35 ms–2.2 s | 47–52 µs | 46–47 µs |
| Tokio, `block_in_place` | the generator's CPUs | 3.0–4.2 ms | under 2 µs | 76–78 µs | 84–86 µs |
| Tokio, `block_in_place` | CPUs of their own | 2.7–3.3 ms | under 2 µs | 71–73 µs | 64–69 µs |

- The same four connections used less often are served as fast as 64: not the connections themselves.
- CPUs of the probes' own change nothing: not the generator competing for CPU.
- Tokio shows it too, at a lower cost.
- The published 859 ms was nearly all wait in the generator, which a served time over 8 ms makes grow for as long as
  the run lasts.

## The chain, traced

[`instrument.py`](instrument.py) records, in a copy of turul-rt, when each probe connection's task is queued, polled,
reads and writes; [`client.py`](client.py) stamps each request on the same clock and [`an.py`](an.py) joins them. One
run of native slots `adaptive:50`, 7,350 probe requests.

| 4 connections, 500/s: the task when the request was sent | Requests | Served, median | p90 |
| --- | --- | --- | --- |
| Parked | 786 | 45 µs | 9.6 ms |
| Still queued, having been woken during its poll | 2,690 | 8.5 ms | 20.3 ms |

Across the three probes (4 and 64 connections at 500 a second, 4 at 50):

- A socket event is noticed and the task queued in 13–27 µs at the median and at most 100 µs at p99.
- From read to reply takes 4–5 µs at the median.
- A task in the next-task slot is polled within 44 µs at p90; one in the queue waits 2.3–5.1 ms at the median and
  16–19 ms at p90.
- Nearly every request is followed by a wake-up during the poll, and that wait is 3.1–5.3 ms at the median.

[`wakes.py`](wakes.py) prints the stack of such a wake-up: `turul_http::Body::collect` polls `hyper`'s incoming body,
whose receiver marks that it wants data and wakes the sender, which is the connection's dispatcher in the same task.

## The fix tried, and why it is not recommended

[`repoll.py`](repoll.py) ([as a diff](repoll.diff)), on a scratch copy of turul-http: a connection that wakes itself
during a poll is polled once more at once, so it no longer queues behind everything. [`with_fix.py`](with_fix.py) ran
the overload study's loads on each server with and without it, five rounds (`a2a` three), with no failures
([`with-fix.tsv`](with-fix.tsv), read by [`summary.py`](summary.py)). `mcp-long` at 100,000 requests a second, medians:

| Server | Control p99 (4 connections) | `probe` p50 (64) | Call p99 | Cancellation p99 | Done a second |
| --- | --- | --- | --- | --- | --- |
| native defaults | 333 → 22 ms | 4.2 → 5.1 ms | 131 → 21 ms | 27 → 20 ms | 89,200 → 88,500 |
| native `SUMMON=any` | 1,706 → 52 ms | 4.8 → 5.1 ms | 88 → 20 ms | 25 → 19 ms | 88,500 → 88,300 |
| native slots `adaptive:50` | 349 → 2,378 ms | 0.06 → 7.3 ms | 38 → 45 ms | 24 → 42 ms | 87,200 → 77,300 |
| Tokio defaults | 18 → 17 ms | 3.7 → 5.8 ms | 17 → 17 ms | 18 → 15 ms | 90,600 → 89,400 |
| Tokio, `block_in_place` | 20 → 340 ms | 0.08 → 6.6 ms | 15 → 78 ms | 15 → 19 ms | 86,600 → 85,700 |

- It helps the two native settings without a short turn, and `SUMMON=any` most: there the five-round ranges of
  control, call and cancellation p99 do not overlap or barely do. On native's defaults the control ranges overlap
  (107–990 against 20–571 ms).
- It hurts the two arrangements that had served idle connections in tens of microseconds. With every request now
  arriving as a fresh wake-up, idle connections lose their place ahead of the queue. Slots with `adaptive:50` also completes 11%
  less; why was not established.
- Within capacity (60,000 a second) and on `a2a-live` at 100,000 (three rounds) it changes little.

So it moves the wait from busy connections to idle ones, among them a control request on a quiet connection. It is not
recommended as it stands, and nothing in turul-rt is changed. A cooperative budget (ADR-002 D10) would not act here: the
wake-up is hyper's and the long polls are computations that complete no runtime operation.

## Limits

- One traced run, of one native profile; the placement table has two runs a row.
- The trace costs something at every queue and poll of a probe's task, and was not measured without it.
- Tokio was not traced: that it shares the cause rests on the common hyper code and on its served times.
- Only `mcp-long` past capacity was traced. A wake-up during a poll costs nothing while the queue is empty.
- Not tried: a smaller drain time for the queue (computations on workers of their own, or idle workers taking from a
  held one), which would shorten the wait without reordering connections.

## Again

Linux, `SERVER_CPUS=0,1,2,3 LOAD_CPUS=6,18,7,19,8,20,9,21,10,22,11,23`, servers built as
[`../overload/setup.sh`](../overload/setup.sh) builds them; the trace from a second copy with `instrument.py` applied.
The raw events are archived ([manifest](../../linux-busy-connection-archive.tsv)).

The rows and scripts call `SUMMON=any` `native-mixed-compute` and slots with `adaptive:50` `native-mixed-compute-2`,
after the profiles that held those settings at the revision measured.
