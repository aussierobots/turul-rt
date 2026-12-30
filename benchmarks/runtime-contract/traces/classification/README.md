# Task classes and workers of their own

Planned 2026-12-30, before any run. The three comparisons ([`three-comparisons`](../three-comparisons/README.md)) ran every native arm with no task class and no compute or `Control` workers, while tuned Tokio handed blocking computation on. This asks what native's existing classification and isolation add to tuned native, against tuned Tokio with `block_in_place` and with a compute pool of the same size. The first two comparisons are not affected and are not rerun: a class with no workers of its own changes nothing a default or a profile runs with.

- **Same processors for everyone:** four, with four serving workers. Compute workers (2, for native and for the Tokio pool alike) and the `Control` worker (1) are more threads on the same four. Two, not four: the loads compute about one processor's worth, the screen of 2026-12-29 ([`tuned-screen`](../tuned-screen/README.md), short windows) had four compute workers raising p99 for native and Tokio alike, and the earlier overload study ([`compute-separation`](../compute-separation/README.md)) had two give the lowest latency and four the most computing done.
- **Loads and windows:** those of the three comparisons, and the harness's `overload` case (a burst of computing beyond the processors, with latency during and after it and the backlog).
- **Arms:** in [`run.sh`](run.sh). `block_in_place` has no arm on `a2a-live`, whose computing yields, and `mcp-stream` computes nothing.
- **Classification in the harness** is by method name, at dispatch, on `/rpc`; streamed requests are not classed.
- **Promotion and the choice of Tokio arm:** the rule in [`pick.py`](pick.py). Three screening rounds, then ten paired rounds for promoted arms only, each with the current best native arm and the chosen Tokio arm beside it. The overload case is confirmed only if the screen shows at least 10% on control or short-request p99 or on the backlog. It keeps both Tokio arms.

**Changed after the screen (2026-12-30):** the rule stopped on any unvalidated overload row, and all three baseline (`mixed-compute`) runs had one: the cancel driver reported clients with no release. In each, their number is exactly the requests that never reached a handler (1001, 816 and 928 of 5,600) and every handler that started was released, so it is the server being behind, not a stranded handler. The rule now accepts that one failure and no other. No threshold changed. The overload latencies of those runs are of the requests that were answered.


## Results

2026-12-30, the measuring machine (x86_64 Linux), server on four processors. turul-rt `96bd2a4`, `turul-http` `f7c6f58`, workload version 4. No build ran beside either run.

### Within capacity: nothing promoted

Three rounds ([`screen.tsv`](screen.tsv), all 99 rows validated), so these are screening figures, not qualification. Geometric mean of every p50 and p99 against the arm without classes; above 1 is slower.

| Load family | Compute workers | Compute and `Control` workers |
| --- | ---: | ---: |
| `mcp-long` | 1.49 | 1.56 |
| `a2a-live` | 1.06 | 1.13 |
| `combined` | 1.14 | 1.24 |
| `mcp-stream` (`Control` only) | – | 1.61 |

- Some named p99 improved (by up to 36% on `a2a-live`, 30% on `combined`), but no arm met the promotion rule.
- Tool calls wait for one of two compute workers: `mcp-long` call p99 at 30,000/s was 915 µs without classes and 3.5 ms with them.
- A `Control` worker raises control p99 several-fold within capacity (`mcp-stream`: 56 to 480 µs), the price of handing the request to another thread on the same processors.
- Tokio behaves alike: its compute pool was slower than `block_in_place` on the computing loads and than no pool on `a2a-live`. Like for like, native with compute workers and Tokio with a pool are close, native ahead on most figures.

### Past capacity: diagnostic evidence

Ten paired rounds of the `overload` case ([`confirm-overload.tsv`](confirm-overload.tsv)): 30,000 short calls a second, and 600 computations of 10 ms a second (6 processor-seconds a second on 4 processors) for 4 s. The only native arm without compute workers here is `mixed-compute`: the default and the other profiles were not measured in this case.

**13 of the 50 rows did not validate**, so this is diagnostic evidence, not a qualification of equal completed work: the cancel driver's operations that never reached a handler before their client left were 7,464 on `mixed-compute` (all ten rounds) and 176 on `block_in_place` (three rounds). Every handler that started was released. The promotion script was changed after the screen to keep such rows (below).

Medians; p99 in µs.

| Arm | Control p99 during | Short p99 during | Release p99 | Computed a second | Processors |
| --- | ---: | ---: | ---: | ---: | ---: |
| native `mixed-compute` | 3,070,530 | 3,291,920 | 260,845 | 529 | 3.99 |
| native, compute workers | 234 | 387 | 274 | 273 | 2.56 |
| native, compute and `Control` workers | 438 | 404 | 291 | 273 | 2.56 |
| Tokio, compute pool | 201 | 385 | 320 | 274 | 2.51 |
| Tokio, `block_in_place` | 56,816 | 162,582 | 55,567 | 481 | 3.99 |

- **`mixed-compute` without compute workers takes seconds** to answer control and short requests during the burst.
- **Native with compute workers and Tokio with a pool of the same size compute the same and both stay responsive; equal latency is not established.** Ten paired rounds, native over Tokio, with 95% intervals: short p99 1.02 (0.97 to 1.08) and control p99 1.19 (1.00 to 1.42), both inconclusive; release p99 during the burst 0.93 (0.77 to 1.12), inconclusive; computations a second 0.996; computing request p99 0.98; server CPU 1.02.
- **The price is computing done:** two compute workers complete about 273 a second against 529 for `mixed-compute` and 481 for `block_in_place`. Four would compute more at more latency ([`compute-separation`](../compute-separation/README.md)); not remeasured.
- A `Control` worker adds nothing once computing is apart.
- **Recovery:** short and control p99 after the burst were under a quarter of a millisecond on every arm. Streamed ticks were not back: their scheduled p99 after the burst was 1,330 ms on `mixed-compute`, 159 ms with `block_in_place`, 33 ms with the Tokio pool and 32 ms with native's compute workers. These count from when a tick was due, so they include more than delivery, and do not show a lasting stall.
- The burst is 4 s: ADR-001's ten-minute overload requirement is not addressed.

## A limit of the comparison

The two isolated arms also differ in how a request is dispatched. Native's classed path reads the method from the JSON, copies the body, spawns a scoped task, runs the whole JSON-RPC dispatch on the chosen worker and awaits it. The Tokio pool dispatches as usual and hands only the computation to the second runtime. Part of the within-capacity cost of classes may be this, so these figures do not show that classification is in itself inefficient. No further experiment is planned.

## What it says about the profiles

The named profiles set no compute workers, and within capacity that is the faster choice. A server that can be offered more computing than its processors can do needs computing classed at dispatch and `compute_workers` set; neither is a default. No profile is changed by this.
