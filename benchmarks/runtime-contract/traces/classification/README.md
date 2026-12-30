# Task classes and workers of their own

Planned 2026-12-30, before any run. The three comparisons ([`three-comparisons`](../three-comparisons/README.md)) ran every native arm with no task class and no compute or `Control` workers, while tuned Tokio handed blocking computation on. This asks what native's existing classification and isolation add to tuned native, against tuned Tokio with `block_in_place` and with a compute pool of the same size. The first two comparisons are not affected and are not rerun: a class with no workers of its own changes nothing a default or a profile runs with.

- **Same processors for everyone:** four, with four serving workers. Compute workers (4) and the `Control` worker (1) are more threads on the same four.
- **Loads and windows:** those of the three comparisons, and the harness's `overload` case (a burst of computing beyond the processors, with latency during and after it and the backlog).
- **Arms:** in [`run.sh`](run.sh). `block_in_place` has no arm on `a2a-live`, whose computing yields, and `mcp-stream` computes nothing.
- **Classification in the harness** is by method name, at dispatch, on `/rpc`; streamed requests are not classed.
- **Promotion and the choice of Tokio arm:** the rule in [`pick.py`](pick.py). Three screening rounds, then ten paired rounds for promoted arms only, each with the current best native arm and the chosen Tokio arm beside it. The overload case is confirmed only if the screen shows at least 10% on control or short-request p99 or on the backlog.
