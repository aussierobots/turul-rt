# M1 step 1: runtime contract and tokio backend

ADR-001 milestone M1 ("Runtime contract"), step 1 only. Branch `m1/runtime-contract`, cut from `m0/baseline`. Nothing is pushed or merged. turul-a2a and turul-mcp-framework are read-only and unchanged by this step; their ports are M1 step 2 and need the maintainer's go-ahead.

## Scope

In step 1, from the maintainer's instruction:

- `turul-rt` contract surface: `RuntimeHandle`, `TaskScope`, `CancellationToken`, time types, sync types (mpsc), `MaybeSend` and `MaybeSync`.
- `turul-rt-tokio` backend. The only crate allowed to depend on tokio.
- A conformance suite that reuses the M0 tokio-baseline workloads, so each M1 figure compares with its M0 counterpart on fig.

Not in step 1, and recorded as deviations or deferrals in the findings: `RuntimeHandle::current()`, `set_default`, the free-function facade, per-task context, `shutdown(grace)`, `spawn_local`, `spawn_blocking`, `TaskBuilder`, `capabilities()`, `RuntimeMetrics`, `broadcast`, `watch`, `Notify`, the `local::` primitives, the test macros with virtual time, and the native and wasm backends (M3 and M4).

## Success criteria

Defined before any code. Each is checked by a command, and the result is recorded in `docs/plans/m1-runtime-contract.md` (findings) and `benchmarks/m1/` (raw data).

1. **No tokio in the runtime crates.** `scripts/check-tokio.sh` passes. `turul-rt` has no `tokio` in its normal graph, and `#![forbid(unsafe_code)]` holds.
2. **Gates pass.** `scripts/ci-gates.sh` exits 0: rustfmt, build, clippy with `-D warnings` on all targets, tests, the wasm32-unknown-unknown and wasm32-wasip2 checks of the four-crate list, `cargo deny`, and both tokio checks.
3. **Conformance suite passes on the tokio backend** in multi-thread and current-thread flavours. It covers: spawn and join returns each output; abort gives `JoinError::Cancelled`; a panic gives `JoinError::Panicked`; dropping a `JoinHandle` detaches; a scope drop cancels its tasks; parent cancel reaches children and child cancel does not reach the parent; a token cancelled before `cancelled()` resolves at once; mpsc is FIFO, applies back-pressure at capacity, and closes when all senders drop; a sleep never fires early.
4. **Workloads run through the contract on fig.** `benchmarks/m1/` runs the seven workloads that step 1 covers (spawn_join, wake_pingpong, mpsc_throughput, timer_accuracy, cancel_latency, idle_memory, runtime_init) with the same parameters, flavours and run count as M0, on fig, and records the host with the results.
5. **Comparison is generated, not typed.** Every M1 figure, and every M1/M0 comparison, comes from a script. The findings tables are rendered from TSV. Overhead is reported with bootstrap confidence intervals. Where an M1 interval does not overlap its M0 interval, the findings say so and name the cost. No threshold is invented; ADR-001 sets none for this step.
6. **Deviations are listed.** Every place the implementation differs from ADR-001 is recorded, with the reason, in the findings. ADR-001 is not edited, apart from the authorised Platforms and Lambda edits already on `m0/baseline`.
7. **Versioning and changelog.** The workspace stays at `0.0.1`, with the change recorded under `## [Unreleased]` in CHANGELOG.md. Nothing is published or deployed, so no bump is made. The choice is stated in the changelog entry.

## Known limits of step 1

- `broadcast_fanout` is not run. ADR-001 specifies broadcast as an own primitive, which needs invariants, loom, property and cancellation tests. That is a separate slice.
- `idle_memory` parks tasks on `CancellationToken::cancelled()` instead of M0's `tokio::sync::Notify`. The per-task cost is therefore that of this design, not of Notify. The findings state this.
- The tokio backend enables `rt`, `rt-multi-thread`, `net` and `time`. M0 enabled `full`. Runtime paths for spawn and timers are the same; the difference is recorded as a confound.
- Loom and Miri are not run. Step 1 has no `unsafe` code. The own `CancellationToken` is built on `event-listener`, whose internals loom cannot model; see the deviations.
