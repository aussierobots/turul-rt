# Why short turns raise A2A p99: counters, oats, 2026-12-25

turul-rt 8a651bd, turul-http 482e6f7, a2a-live-100k under oha, server masked to CPUs 0-3, load on the other die, 10 rounds, order rotated. Servers: native default; tasks7 (hand-off, TURN=tasks:7); slots7 (worker-local-slots, tasks:7); Tokio e7. `plain` is untouched; `measured` adds the executor's counters feature (native), an epoll_wait counting shim, /proc snapshots and perf stat.

## Answer
No counter shows where the time goes: these are means and totals and cannot place a p99. One is large enough to cover `tool` alone: the async-io and watcher threads' run-queue wait rises from 112 to 156 to 163 ms a second (ranges apart; mostly async-io, which serves the timers: about 17 to 26 to 28 us a wake in the round looked at), against about 1 ms a second for +175 us on the slowest 1% of tool calls. Not tested, and that `tool` waits on a timer is an inference. For `send`, the workers' extra run-queue wait (11 to 16 ms a second) falls short of the about 84 needed unless one delay holds up several requests.

## The cost repeats uninstrumented (plain, p99 us, median of 10: default, tasks7, slots7, e7)
send 429, 565, 670, 406. stream 474, 678, 802, 367. poll 427, 490, 619, 324. tool 1700, 1875, 2062, 1700. control 305, 446, 278 (216-759), 177. tasks7, which differs only by TURN=tasks:7 (a fixed count in place of a timed millisecond), is above the default in 10 of 10 paired rounds on send, stream, control and tool and 9 of 10 on poll: it is the turn. slots adds more on send, stream, poll and tool (10 of 10), and does not raise control. With counters on the rise is smaller for some loads (tasks7 minus default, plain then measured: poll +63/+66, send +136/+143, stream +204/+168, tool +175/+134, control +141/+30), so the measured runs cannot speak for control. In the other direction p50 falls: poll 144, 78, 77, 74; stream 103, 51, 48, 48.

## What differs between default and the short turn
- Zero-timeout epoll_wait: 166/s to 23.4k/s (19 ms a second inside, about 0.02 core). Tokio e7 does 28k/s and has the lowest p99, so looking need not be costly; that does not clear it in native.
- Events per blocking call: 9.6 to 4.1 (tasks7), 3.2 (slots7). Events now arrive about two to one through a busy worker's look (derived: calls times events per call; total about 106k to 108k/s either way). Blocking calls: 10.9k, 8.8k, 11.1k/s.
- Steals per request: 0.94 to 0.74 / 0.72 (of 2.33 task runs).
- Wake-ups per request: 0.28 to 0.245 (tasks7), 0.28 (slots7). Woken for nothing: 0.105, 0.105, 0.134.
- Worker run-queue wait (ranges overlap): 1.1 to 1.6 / 1.7 us a timeslice on average (27 to 38 / 42 ms a second over four workers).
- async-io and watcher threads: run-queue wait 19 to 28 / 29 us a timeslice, 112 to 156 / 163 ms a second.
- About the same: CPU (1.6 cores), context switches (about 29k to 31k/s), CPU migrations (about 2.3k/s). Worker voluntary switches 24.1k, 22.5k, 24.4k/s.
- Per-request counters span the server's whole life, warm-up included.

## Differs from Tokio e7, but not with the turn
Migrations 2.3k/s against 135/s; worker involuntary switches about 900/s against 53; context switches 31k/s against 20k; worker run-queue wait 1.1 to 1.7 us against 0.2.

## Not measured
perf sched: tracefs and perf_event_paranoid are back to their normal settings, so run-queue delay is a mean from schedstat, not a distribution; a rare long delay could hide in it. Waiting inside the executor's queues is not visible to any of these counters. Tokio has no counterpart for steals and wake-ups here.

## Inferred, not tested
The earlier stamped trace (/home/nick/turul-evidence/http-stage-trace-2026-12-25/report.md) put tasks:7's extra control p99 (against e7) in wake to poll, with more tasks ahead on the polling thread. With the events/steals figures above, one candidate is that work taken by a busy worker's look waits in that worker's queue and is moved less often. Nothing here measures that wait.
