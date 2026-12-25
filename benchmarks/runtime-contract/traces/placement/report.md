# Why the CPUs 0-3 mask differs from one CPU per worker, oats, 2026-12-25

turul-rt a6b20ef, turul-http de80308, a2a-live-100k under oha, 12 rounds (odd ones sampled), no failures. Placements: mask (server on CPUs 0-3, load on the other die), pinned (same, one CPU per worker), none (no affinity on server or load). Servers: hand-off tasks:7 uncapped, the same with BUSY_EVENTS=32, tokio e7. Sampled rounds read every server thread's state and CPU each 2 ms for 5 s; under mask uncapped sampling does not move median p99 materially (561 against 572) but widens its range; under none uncapped sampled p99 is 11% higher. A sample reads threads one after another, so it is not an instant.

## The difference repeats
poll p99 us, median of 12, mask / pinned / none: uncapped 572 / 346 / 433; busy32 381 / 320 / 395; e7 324 / 301 / 346. Unsampled uncapped: 572 / 338 / 426. Send and stream follow the same pattern; p999 more so (poll 1432 / 459 / 722).

## What goes with it (measured; uncapped unless said)
- Under the mask, two runnable workers are on one CPU in 4.5% of samples, never when pinned (true by construction there, as are its zero migrations); in nearly every such sample (650 of 653) another of CPUs 0-3 had no runnable server thread. e7 under the same mask: 0.4%.
- Worker run-queue wait, 4 workers together: 44 ms/s mask, 2.3 pinned (e7 3.1 and 0.13). About 45 ms/s is what 4.5% of time with one worker waiting would give.
- How long sharing lasts: of shared pairs, the share still shared 2 ms later is 15.1% uncapped (657 pairs), 4.5% busy32 (514), 31.7% e7 (63), so about 99, 23 and 20 persistent ones, in the order of poll p99 (572, 381, 324). Uncapped has the same pair on the same CPU for 3 or more samples in 5 of 6 runs, busy32 never past 2. So the cap may work by cutting long sharing (it lowers p99 to 381 while the share of samples falls only 4.5 to 3.3% and wait 44 to 35 ms/s; pinned it changes little, 346 to 320). A lead on small counts; a pair may also have met again.
- Worker migrations: 1750/s mask, 0 pinned (e7 140). Involuntary switches 820 against 397 /s.

## What does not explain it
- Other threads (watcher, async-io), by their totals: they wait about 150 to 165 ms/s for a CPU and share one with a worker in 15 to 19% of samples under mask AND pinned, so they do not differ by themselves. An interaction is not ruled out (open, untested): under the mask their wakes may lead the kernel to move a worker, which cannot happen pinned, and tokio's equivalents are idle.
- CPU used (1.6 cores) and voluntary switches (23-24k/s) are alike.
- Under `none` the wait is 16 ms/s and p99 lies between, but that placement also puts load on the server's CPUs, uses SMT siblings (7.6% of samples) and both dies (7%), so it does not test the mechanism.

## Inferred
Under the mask the kernel often leaves two workers on one CPU while no server thread is runnable on another (other work there was not sampled); the waiting worker's queued tasks, and any events its look took, stop with it. This is correlational: pinning removes sharing and migration together, so migration cost is not separated from waiting behind another worker. Why native's workers are stacked about ten times as often as tokio's is not established (they migrate 12 times as often). Not measured: how long each stall lasts beyond the 2 ms figures above, whether a stalled worker held the reactor, and no per-request link. Across the 6 sampled uncapped mask runs p99 (406-889) rises with wait (39-51 ms/s): Pearson about 0.8, n=6.
