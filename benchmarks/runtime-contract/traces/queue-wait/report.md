# Executor queue waiting with short turns, oats, 2026-12-25

turul-rt 8a651bd and turul-http 482e6f7 with the server-side stage probe (plus one row per externally woken poll) and an epoll_wait logging shim; a2a-live-100k under oha, server masked to CPUs 0-3, 5 rounds, probe and untouched alternated. Servers: native default; tasks7 (hand-off, tasks:7); slots7 (slots, tasks:7); Tokio e7.

## The rise shows instrumented
Request p99 us, default to tasks7, untouched and instrumented: send 441->608 and 488->669; stream 480->694 and 563->762; poll 467->542 and 473->600; control 338->454 and 385->507. slots7's send, stream and poll rise in both modes; its control p99 does not (338->317, 385->378).

## Finding (measured with the probe on; the cause is inferred)
- wake->poll p99 rises from 300 us (default) to 491 (tasks7) and 546 (slots7); e7 359. p50 is level (40 to 48).
- With short turns the busy look delivers most wakes (64 to 65% of polls, against 3% by default), and it is 87 to 89% of the slowest 1% of wake->poll (default: 13%; blocking waits are 87% there).
- A busy-look wake is already slow by default: p99 776 us, against 587 / 691 on tasks7 / slots7. Short turns do not make it slower; they raise the share of polls woken that way from 3% to 64-65% (the default's 3% may not be representative). Blocking-wait wakes (returns of an epoll_wait with a timeout, not necessarily a sleep) have p99 296 / 283 on tasks7 / slots7; e7's busy-look p99 is 372.
- The slowest 1% on tasks7 / slots7 have 108 / 117 tasks ahead on the polling thread (p50), default 55, e7 81.
- Movement, as an observation only: 31 to 32% of that tail was moved off the waking worker (default 50%, e7 59%); over all polls 60% falls to 38-40% (polls woken by a thread that polls nothing count as not moved, and that row's "0%" is not a measurement). Moved busy-look wakes are slow too (p99 529 / 640 us) and e7 moves a similar share, so less movement is not shown to cause the wait.
- epoll_return->wake is small (p99 12 to 16 us at most): the time is after the wake.
- Inferred: a look's events queue on the worker that looked, behind what it already has. Queue depth was not sampled; tasks ahead counts polls between wake and poll on that thread.
- The connection serve task is 93% of wakes and 97 to 99% of the slowest 1% on all four servers.

## Table (pooled over runs)
```
columns:	native	tasks7	slots7	tokio-e7
externally woken polls	2662974	2661677	2555015	2441642
wake->poll us p50 / p99 / p99.9, all	40 / 300 / 625	45 / 491 / 1452	41 / 546 / 1657	48 / 359 / 823
wake->poll p99 per run, median [min-max]	285 [283-339]	505 [471-518]	546 [471-691]	365 [340-371]
events per returning call: looks, blocking	23.5, 11.6	15.9, 4.8	15.6, 3.7	11.9, 2.7
share of polls moved off the waking worker	60%	40%	38%	39%
-- woken by busy look
  share of polls	3.2%	64.3%	64.7%	78.5%
  wake->poll p50 / p99	89 / 776	87 / 587	85 / 691	72 / 372
  moved to another worker	57%	38%	36%	39%
  tasks ahead on polling thread p50 / p99	15 / 124	14 / 105	13 / 111	11 / 80
  epoll_return->wake p50 / p99	4 / 16	3 / 12	3 / 12	1 / 5
  wake->poll p99, moved	466	529	640	398
  wake->poll p99, stayed	1196	620	715	344
-- woken by blocking wait
  share of polls	87.6%	26.9%	26.1%	13.7%
  wake->poll p50 / p99	46 / 300	15 / 296	11 / 283	9 / 190
  moved to another worker	63%	51%	49%	56%
  tasks ahead on polling thread p50 / p99	8 / 57	2 / 45	2 / 39	1 / 29
  epoll_return->wake p50 / p99	4 / 14	2 / 9	1 / 8	0 / 4
  wake->poll p99, moved	288	225	192	183
  wake->poll p99, stayed	323	364	388	203
-- woken by a running task
  share of polls	7.4%	7.0%	7.4%	7.7%
  wake->poll p50 / p99	2 / 17	2 / 130	2 / 9	3 / 30
  moved to another worker	30%	25%	21%	1%
  tasks ahead on polling thread p50 / p99	0 / 10	0 / 38	0 / 2	0 / 11
  wake->poll p99, moved	15	185	5	307
  wake->poll p99, stayed	18	105	10	20
-- woken by a thread that polls nothing
  share of polls	1.8%	1.8%	1.8%	0.0%
  wake->poll p50 / p99	3 / 152	3 / 342	3 / 339	-
  moved to another worker	0%	0%	0%	-
  tasks ahead on polling thread p50 / p99	0 / 29	0 / 61	0 / 62	-
  wake->poll p99, moved	-	-	-	-
  wake->poll p99, stayed	152	342	339	-
-- the slowest 1% of wake->poll (each server's own p99 as threshold)
  share woken by busy look	13%	89%	87%	97%
  share woken by blocking wait	87%	9%	12%	3%
  share woken by a running task	0%	2%	0%	0%
  share woken by a thread that polls nothing	0%	1%	1%	0%
  share moved	50%	31%	32%	59%
  tasks ahead on polling thread p50	55	108	117	81
  share with no task ahead	0%	1%	1%	0%
-- how many polls exceed 100, 250, 500 us, share by waker class
  over 100 us: share of all polls	21.98%	31.80%	31.06%	30.49%
    of which busy look	6%	91%	93%	98%
    of which blocking wait	93%	9%	7%	2%
    of which a running task	0%	0%	0%	0%
  over 250 us: share of all polls	2.20%	7.69%	7.69%	5.08%
    of which busy look	10%	94%	95%	99%
    of which blocking wait	89%	5%	4%	1%
    of which a running task	0%	0%	0%	0%
  over 500 us: share of all polls	0.17%	0.96%	1.15%	0.20%
    of which busy look	29%	88%	88%	90%
    of which blocking wait	68%	9%	11%	9%
    of which a running task	1%	2%	0%	0%
```
