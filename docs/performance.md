# What has been measured

Where performance stood when research was parked, 2026-12-31. **Performance qualification is not met, and production readiness is not established.**

These results are from synthetic MCP and A2A loads on one Linux machine, not from real agent applications, except where said.

- Where computing and quick requests share a server and there is capacity to spare, Turul Native is far ahead of Tokio with its default settings.
- Against a tuned Tokio it is ahead only in part. It is behind on some A2A traffic, including how quickly a cancelled request is released.
- Offered more computing than the processors could do, the native `mixed-compute` profile took seconds to answer control requests, far longer than a tuned Tokio, until computing was marked and given workers of its own. Other profiles were not measured there, and with workers of its own computing completes less.
- On `turul-a2a`'s own server, in a run that was not scored, native's slowest card and task reads were far quicker than Tokio's, and it used more processor time on every load.

The evidence: [the three comparisons](../benchmarks/runtime-contract/traces/three-comparisons/README.md), [overload and task classes](../benchmarks/runtime-contract/traces/classification/README.md) and the [A2A integration](../benchmarks/runtime-contract/traces/a2a-integration/). The criteria a result has to meet are in [ADR-001](adr/ADR-001-shared-runtime-transport-durable-execution.md) (Confirmation), and what remains is in the [roadmap](plans/roadmap.md#after-parking-what-remains).
