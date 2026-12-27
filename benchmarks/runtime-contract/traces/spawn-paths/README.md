# Would a concrete spawn path be worth building

One bounded assessment (2026-12-28, rustc 1.101.0, tokio 1.55, Apple M5 Max) of spawn paths generated or
monomorphised for the backend. **Recommendation: do not build one.**

| Backend | What a concrete path could remove | Figure |
| --- | --- | --- |
| Native | nothing: a spawn already allocates once (`turul-rt-native/tests/allocations.rs`), and eight further virtual calls cost 2 ns | [`performance-investigation.md`](../../../../docs/plans/performance-investigation.md) |
| Tokio | two of its three allocations: 338 ns of a 465 ns gap with glibc's allocator, about 74 ns with jemalloc | [`traces/spawn-alloc`](../spawn-alloc/report.md) |

**What it would cost.** A contract that does not name the backend erases the future, so the backend's own machinery is
compiled once. A concrete path compiles it for every future type ([`measure.sh`](measure.sh), [`paths.tsv`](paths.tsv),
200 trivial futures):

| Path | Stripped binary | Rebuild |
| --- | --- | --- |
| Concrete | 1.98 MB | 5.2 s |
| Erased | 0.85 MB | 0.56 s |

That is about 5.7 KB and 23 ms for each future type. It is a comparison of Tokio's own spawn with and without erasure,
not of a built Turul path.

**What it could gain an application.** Calculated, not measured: the RPC server spawns up to two tasks for a stream
request and none for a unary one, and streams are about 6% of the A2A load and 7% of the MCP load. At 465 ns a spawn that
is at most about 0.4% of the processor time of a request, against the 5% gain a change has to show.

**Why it cannot be had without changing the API.** A library spawns through `RuntimeHandle` without knowing the
backend, and core may not name Tokio, so neither a macro nor a feature can hand Tokio a library's concrete future. A
path for application code that names Tokio is `tokio::spawn` itself. Compile-time configuration of the backend is
unaffected: `#[turul_rt::main]` selects it as before.
