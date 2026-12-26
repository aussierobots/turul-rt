# How native's busy previous CPUs come about: the existing scheduler trace, oats, 2026-12-26

No new capture: the trace of `../sched-wake/` (turul-rt a6b20ef, turul-http de80308, CPUs 0-3 mask, a2a-live at
100,000 a second; native hand-off with 7-task turns and Tokio with `event_interval` 7, 4 runs of 3 s each). Scripts
`chain.py`, `chain2.py`, `chain3.py`; tables beside them. Each repeats `wake.py`'s parsing (and its opening
comment, which describes `wake.py`'s own tables). Figures are wakes of a server
worker by a server worker: native 222,427, Tokio 203,019. "Busy" is the previous CPU of the woken worker being
occupied at the wake.

## Not supported: two workers waking each other

Where the waker holds the woken worker's previous CPU, the waker had last been woken by that same worker in 5.2% of
native's cases, against 11.5% over all native wakes (Tokio 3.2% and 12.9%).

## When the wakes are sent

Wakes sent within 10 µs of the waker's own wake-up are a like share of each (34.1% and 33.4%), so more of them does
not explain the difference. Native does send sooner overall: within 50 µs, 55.7% of wakes against 48.9%, with a
median of 31 µs against 59. The larger difference is how often a wake finds the previous CPU busy, at every delay.

| Sent after the waker was woken | Native share | busy | moved | Tokio share | busy | moved |
| --- | --- | --- | --- | --- | --- | --- |
| under 10 µs | 34.1% | 11.9% | 10.8% | 33.4% | 1.5% | 1.4% |
| 10 to 50 µs | 21.6% | 6.1% | 2.9% | 15.5% | 0.4% | 0.3% |
| 50 to 200 µs | 10.5% | 6.8% | 2.3% | 12.4% | 0.3% | 0.2% |
| over 200 µs | 33.7% | 2.9% | 1.5% | 38.7% | 0.3% | 0.3% |

The difference is concentrated: of native's 4.80 points of wakes that were both busy and moved, 3.55 are sent within
10 µs (Tokio 0.46 of 0.64), which is 3.09 of the 4.16 points between the two.

## How the worker in the way got there

Wakes whose previous CPU is held by a server worker, by route; share of those, and points of all wakes. Busy wakes
with no server worker running there are left out: 4,331 on native (27.6% of its busy wakes, 1.95 points) and 83 on
Tokio (5.6%, 0.04).

| Route | Native | Tokio |
| --- | --- | --- |
| a worker other than the waker | 36.9% (1.89) | 39.6% (0.27) |
| the waker, woken in place, so both have this CPU as home | 27.3% (1.40) | 26.5% (0.18) |
| the waker, moved there by its own wake | 22.8% (1.17) | 16.7% (0.11) |
| the waker, moved there since its wake | 13.0% (0.67) | 17.1% (0.12) |

## What follows

Native has 5.7 to 10.2 times as many of each route as Tokio (7.0 another worker, 7.7 woken in place, 10.2 moved by its
own wake, 5.7 moved since). No one route stands out, so no change is made on this account. The trace does not show what
first puts two threads on one CPU. It narrows the place to look to wakes sent within 10 µs of the waker waking, and to
CPUs held by threads other than the workers, which are far more common on native.

Limits: figures are pooled over four runs with no per-run ranges, and Tokio's routes rest on 232 to 550 events each, so
small differences between the columns mean nothing. "Woken in place" is an upper bound: a waker moved between its wake
and its first run by another thread is counted there. Not examined: the part played by the timer thread and the watcher
beyond what `../sched-wake/` reports.
