# Stealing one task against half a queue (at most 32), oats, 2026-12-25

turul-rt 65353e8bf7acb8c3fd1acc32dd0ffbb80cc11c6f94ebc8633703d6b06a8689b2 (steal-half), turul-http 482e6f7 (= main). One native binary, TURUL_RT_NATIVE_STEAL=one|half. No CPU mask or pinning on server or load (the two earlier runs today held the server to CPUs 0-3 and load on the other die, so their figures are not comparable). oha, CONTROL_RATE=500, 6 untraced rounds, arm groups rotated and pair order swapped each round, no failed requests.

## Verdict: half fails the bar fixed in advance, on both schedulers
a2a-live-100k p99 us, median of 6 (one -> half; paired ratio, rounds lower):
- hand-off tasks:7: poll 416->378 (0.913, 6/6), send 478->444 (0.954, 6/6). Lower in every round, but by less than one's own range across rounds (poll 370-485, send 431-510).
- slots tasks:7: poll 396->380 (0.975, 5/6), send 465->452 (0.983, 5/6). Inside the spread.
On a paired reading instead of the range, hand-off passes the latency half (mean paired difference -35 us, sd 21, poll; -26, sd 15, send) and fails on the guard alone; slots fails under range, sd, IQR and paired readings.
MCP guard (no p50/p99 above 1.05x of one) is broken (MCP ratios are of medians; A2A ratios above are paired):
- hand-off, mcp-long-30k p99: call 1.07, list 1.09, notify 1.06 (higher in 6/6). mcp-long-60k p50: control 1.27, progress 1.15, notify 1.06.
- slots, mcp-long-60k p50: progress 1.11.
Half also helps some MCP p99: mcp-long-60k hand-off notify 0.80, progress 0.80, control 0.86, call 0.87; slots notify 0.89, progress 0.89; mcp-long-30k slots p99 notify 0.88, progress 0.92, hand-off p50 notify 0.90, progress 0.88. a2a-live-100k stream p99: hand-off 0.86, slots 0.88. Outside the bar, hand-off mcp-long-30k p99.9 is worse in 6/6 (call 1.15, list 1.14, notify 1.14, control 1.09). The slots guard breach is the weaker one (one figure, 5/6, paired 0.92-1.39).
Against e7, a2a-live-100k p99 (half / one): hand-off poll 1.10/1.21, send 1.01/1.09; slots poll 1.10/1.15, send 1.03/1.06. All arms' MCP p99 except tool are far below e7 (0.04 to 0.22).

## Probe, a2a-live-100k, 3 rounds (instrumented; see pan.txt)
hand-off one/half, slots one/half, default:
- wake->poll p99 us: 424/431, 453/412, 312 (pooled). p50 43-53.
- queue depth at push mean: 17.3/17.1, 17.4/16.6, 16.4. p50 8/11, 9/10, 5.
- workers flagged asleep at push, mean: 0.38/0.37, 0.31/0.32, 0.97 (none idle: 82/82, 84/83, 55%).
- successful steals from workers' queues per run (slot steals are not counted, so the slots figures are not totals): 556k/209k, 501k/190k, 745k. Tasks per steal (a lower bound under concurrent steals): 1.0/4.0, 1.0/4.1 (p99 29), 1.0. Tasks moved by stealing per local push: 0.30/0.45, 0.27/0.42, 0.40.
- polls begun by the polling worker between wake and poll, slowest 1% (p50): 62/83, 67/86, 57 (not a queue length: for a stolen task it is the thief's own work).
So half steals fewer times and moves more tasks. Hand-off: probed wake->poll p99 does not fall and median depth rises 8->11. Slots: probed wake->poll p99 (453->412) and mean depth (17.4->16.6) fall a little.
- Probed request p99 (median of 3, one->half) does not reproduce the hand-off gain: poll 482->510, send 558->591. Slots: poll 566->513, send 572->573. So the probe does not explain the untraced hand-off gain.

## Does the p99 rise still show?
Not cleanly in this setup. wake->poll p99 is above the default's under the probe (pooled 312 against 412-453). Request p99 is not uniformly: untraced, short turns (one) have poll 416/396 against default 440 (no rise), send 478/465 against 430 (rise); probed, poll 482/566 against 539, send 558/572 against 520. The default's probe rounds ran after the others, not interleaved.

Depth, idle and moved counts cover each server's whole life; wake->poll covers the steady window.
