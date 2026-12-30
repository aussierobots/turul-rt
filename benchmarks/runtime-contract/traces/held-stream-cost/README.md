# What holding event streams costs, on Linux

2026-12-31, the measuring machine (x86_64), turul-rt `dbe1494`, `turul-http` `9801f94`, the `turul-http-rpc` server
with four workers and no task classes, holding 1,000 streams that each get two events a second.
[`cost.py`](cost.py) alternates the backends over five rounds and reads the server's processor time and thread
sleeps from `/proc` over eight seconds; [`cost.tsv`](cost.tsv) is its output. No build ran at the start; one was
seen as the last round ended.

| Median of five rounds | native | Tokio |
| --- | --- | --- |
| Processor, in cores | 0.028 | 0.017 |
| Thread wake-ups a second, for 2,000 events | 9,737 | 2,251 |
| Memory a stream, KiB | 27.7 | 27.9 |

Native's processor time is 1.66 times Tokio's (1.57 to 1.95 by round). The load is small in absolute terms:
about 14 and 8 microseconds an event.

**By thread** ([`threads.log`](threads.log), one run each, `BY_THREAD=1`): `async-io`'s timer thread makes 5,701
of native's wake-ups a second, its five other threads 4,136 between them; Tokio's four workers make 2,313. Native's
timers are `async-io`'s whatever the driver (ADR-006 D4); Tokio fires its own on its workers, a millisecond apart
(the harness's timer lateness: about 1 ms against 10 microseconds). That the timer thread is the cause of the extra
processor time is a lead, not shown: it needs timers on the runtime's own reactor to compare.
