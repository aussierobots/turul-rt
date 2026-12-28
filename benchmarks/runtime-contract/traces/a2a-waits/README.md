# Where A2A requests wait

> **Stream and progress figures from the agent loads are withdrawn** (2026-12-28). The `stream` load (`a2a`,
> `a2a-live`, `combined`) and the `progress` load (`mcp-long`, `combined`) called a method that does not stream, and
> measured a one-event error reply counted as a success. Held events (`live`, `ticks`) and the runtime's own harness are
> not affected. **Everything else from these loads is provisional**, advantages included, until confirmed on corrected
> ones: arms were given the same requests, but of a load without that streaming work
> ([detail](../../../../docs/plans/performance-investigation.md)).

`a2a-live-100k` on the Linux machine, server on four CPUs (`mask`: unpinned; `pinned`: one worker per CPU), four rounds
of each. `default` is native as built; `tuned` is `worker-local-slots`, `tasks:7`, 32 busy events; `tokio-e7` is Tokio
looking every seven tasks. turul-rt 7b9472b; turul-http 5ae5e1e for the thread trace and 43783e3 for the task probe.
No request failed.

- [`an-threads.txt`](an-threads.txt), from `run.py` and `an.py`: scheduler events only, how long a woken thread waited
  to run.
- [`an-tasks.txt`](an-tasks.txt), from `run2.py` and `an2.py`: a task probe ([`queue-wait`](../queue-wait/) patches and
  `epoll.c`) joined with the scheduler events of the polling thread.
- [`medians.md`](medians.md): request p99 in the second set, with the probe and without.

## Found

- A woken worker thread runs within 4 µs at p99. At p999 native's workers on `mask` take longer (157 µs `default`,
  408 `tuned`, Tokio 8), and they are preempted more often (about 475 a second against under 60).
- Of task waits over 250 µs, 95 to 100% of the time the polling thread was on a CPU, having started a median of 42 to
  56 other polls since the wake. Tokio is alike. That this is queueing behind other tasks is read from those two; the
  probe does not show whether another worker was free.
- Time from a socket becoming ready to the next `epoll_wait`, estimated for a random arrival, p99: native default 280 µs
  (`mask`) and 236 (`pinned`), `tuned` 35 and 33, `tokio-e7` 46 and 45. `tuned` takes at most 32 events in a busy look
  and reaches that over 1,000 times a second, leaving sockets for a later look, so its figures are lower bounds.
- Task wake to poll, p99: default 348 and 297 µs, `tuned` 435 and 347, `tokio-e7` 392 and 364.
- Default native has a socket wait that the others mostly lack, on top of its task wait. The `tuned` settings together
  (another scheduler, short turns and the event limit) cut it, and the task wait grows by 87 and 50 µs. Without the
  probe, poll p99 falls (484 to 375 µs and 450 to 388) and send p99, the larger load, does not (434 to 444, 408 to 416).
- Whether these stages account for `tuned` native's request p99 being above `tokio-e7`'s: on `mask` the task wait
  could (43 µs more, against 39 µs in poll p99 without the probe); on `pinned` it does not (17 µs less, against 80 µs
  more). The stages are from probed runs and those request figures from unprobed ones.
- A lead, not tested: native's timer thread and another helper thread, neither a worker, wait 0.7 to 1.2 ms at p99 for a
  CPU when a worker wakes them (not when a timer does). Tokio has no such thread. The trace does not show a request
  waiting on either.

No change to the scheduler follows from this.

## Limits

- The probe raised request p99 (tool calls aside) by 8 to 45%: most on `tuned` on `mask`, most on `tokio-e7` on
  `pinned`. Comparisons of stages between those two carry that.
- The `epoll_wait` figure assumes arrivals spread evenly in time and one reactor.
- Percentiles of separate stages do not add up to a request's.
- Three seconds are traced from each run.

Raw data, compressed: `a2a-waits-2026-12-27/raw.tar.zst` in the evidence folder of the Linux machine, with one copy,
SHA-256 `c1031d3d57fa259addff16dfe7b2204f00f216cd9a77a21e12322ccca98bf522`.
