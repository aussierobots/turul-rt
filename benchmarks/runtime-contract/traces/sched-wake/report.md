# What differs at wake time: the existing scheduler trace, oats, 2026-12-26

No new capture. Trace of 2026-12-26 (turul-rt a6b20ef, turul-http de80308, CPUs 0-3 mask, a2a-live-100k; native hand-off tasks:7 and tokio e7, 4 runs of 3 s each). Scripts wake.py and an*.py; tables wake.txt.

## Capture checks
No LOST records in `perf report --stats` or in perf's own stderr for any of the 8 files; perf script returned 0 for all, its stderr only "'trace' not valid for ... events" lines.

## Decision rule (fixed beforehand): the gap is explained by the conditions at the wake
Migrations per wake of a server worker by another worker: native 5.03%, tokio 0.65%. Bins: previous CPU busy x sleep (<10, 10-50, 50-200, 200-1000, >1000 us) x any of CPUs 0-3 idle. 98.6% of native's wakes are in bins with 100 wakes on both sides.
On those: native 4.98%, tokio 0.63%; tokio reweighted to native's mix 5.00%. Gap 4.34 points, after reweighting -0.02 (under 2.2). Splitting "busy" into a server worker or other: after reweighting 0.22 of 4.17, which tests only idle and busy-with-a-worker, as every busy-otherwise bin has under 100 tokio wakes. All wakes: 0.01 and 0.25. So the rule says next: native's wake timing and worker selection, not kernel placement (that follows from the rule; this trace does not show it).

Early wakes (sent while the worker was still going to sleep; 7.1% of native worker wakes, 7.5% of tokio's) are recorded at its switch-out, so their "busy" is what runs next and their sleep 0. Without them: native 4.76, tokio 0.65, reweighted 4.61, gap 4.10, left 0.15 (busy 6.8 against 0.76%; sleep p50 60 against 71 us). Tokio's first run is an outlier (1.44% busy against 0.46-0.52); without it tokio moves 0.36% and the verdict holds.

## What differs
- The woken worker's previous CPU is busy at 7.1% of native's worker wakes and 0.7% of tokio's (by run 5.4-8.0% against 0.46-1.44%).
- In either runtime a wake that finds it idle moves the worker 0.0-0.5% of the time; one that finds it busy after 10 us or more of sleep, with an idle CPU, 96-100% pooled (86% when async-io is on it, 69% the watcher). Below 10 us, about 40-50%.
- Native worker wakes by what is on the previous CPU (wakes, share moved, points of the 5.03%): the waker itself 7188, 91%, 2.93; another worker 4196, 87%, 1.63; async-io 3679, 10%, 0.17; watcher 539, 13%, 0.03. About a third of the async-io ones are the early-wake artefact. Tokio's busy previous CPUs are the waker (57%) or a worker (37%).
- Idle CPU available is nearly always true (98.7 / 99.9%); wake-to-run delay is alike (p50 1, p99 5 / 3 us). The shorter native sleep (p50 45 against 70 us) is mostly the early-wake artefact.

## Attribution window (by-cause shares, 10 / 50 / 200 us)
Migration shares do not change. Native onsets: stopper 41 / 48 / 53%, worker wake without a move 54 / 46 / 41%. Native shared time by what started it: worker wake without a move 77 / 76 / 73%, stopper 13 / 15 / 17%. Tokio moves alike (onsets: stopper 34-49%; time 79-76% worker wake).

## What this supports, and what is inferred
Supported: the kernel places a woken worker alike for both runtimes given these conditions; native meets the moving condition about ten times as often.
Inferred, not shown: that most of native's extra worker-wake moves come from wakes made while the previous CPU holds the waker or another worker, so migration is a symptom of where the runtime's threads are when it wakes. That condition may itself be fed by earlier moves and stacking (a loop this trace does not separate). "Busy" is the kernel's own input to placement, so its explaining the moves is expected; it does not say why native's CPUs are busy when it wakes. async-io's occupancy adds little to worker-wake moves (0.17 of 5.03 points). Wakes made by async-io are separate: 18.6% move, 14% of all worker migrations.
