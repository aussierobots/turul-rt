# Agent workloads

Design only, supporting ADR-001 (Proposed). Nothing here selects a default, migrates a framework or changes a crate.
Mixes, grids and percentages are proposals, not observed traffic.

## What the sibling repositories offer

- `turul-agent-skills`: `discover`, `load`/`load_str`, `validate`, `to_prompt`, `activation`; synchronous, with a test that
  forbids Tokio.
- `turul-agent-card`: `turul-ai-catalog` offers `parse`, `validate` and `to_canonical_vec` with no normal dependencies. It
  alone is used: `turul-ai-catalog-client` uses `reqwest::blocking`, which must not run on a Tokio runtime thread,
  `-trust` depends on it, and the storage, Lambda and command-line crates use Tokio.
- The A2A and MCP servers cannot run on native before migration. Until then their workloads are protocol-shaped, and
  ADR-001's framework gate stays open.

## Workloads

| Name | One operation | Source |
| --- | --- | --- |
| `catalog` | parse and validate one document | `turul-ai-catalog` |
| `skills` | `load_str`, then `activation` | `turul-agent-skills` |
| `a2a` | card, send, get, stream, cancel | the routes of `turul-a2a` |
| `mcp` | `tools/list`, `tools/call`, `skills/list`, `skills/get`, `subscriptions/listen`, `tasks/get`, `tasks/cancel` | MCP 2026-07-28 and extension crates |
| `agent` (first priority) | catalog, card, skill, three tool calls (one computing and yielding), a 16-event stream | the above |

`agent` sessions run concurrently. Proposed: a tenth cancelled during a tool call, a tenth during the stream, and a separate
control and status probe. An MCP request is cancelled by closing its response stream; an MCP task by `tasks/cancel`.

## Fixtures

Copied with source path, commit and digest, and read into memory before timing. No network, model or clock-dependent
content. Candidates: `turul-ai-catalog/tests/fixtures/{spec,upstream}`; the skills under
`turul-agent-skills/examples/skill-llm/skills` (licences of `reference/` to check) and the MCP framework's skills plugin;
text from the A2A examples. File-system `discover` is timed apart, off the runtime: the contract has no `spawn_blocking`.

## Fair comparison

- **Equal completed work.** Computation is a fixed number of rounds, never a wall-clock duration: a task that waits must not
  compute less, and a slow cancel must not add work unless it is reported as work. Streams are fixed in number, not length of
  time.
- **Equal offered load.** Open-loop arrivals, latency from the scheduled arrival, shortfall reported. Saturated loopback
  figures on this host do not rank servers.
- **Equal tuning.** Both sides get the same number of settings, tuning workloads and runs; choices are frozen and then
  measured on a mix not used to tune. Defaults are always reported too. Native's default when this was written was the reference executor, which
  is barred as a final default, and is labelled so.

## Metrics

Verified operations completed and shortfall; p50, p99 and p99.9 for control, short requests, first event and event gap; time
from cancel to the work released; processor time per verified operation over one window; peak and settled memory; leaked
handlers (none allowed). Paired rotated runs, with intervals and raw rows.

## Matrix

One and four workers.

| Side | Default | Tuned |
| --- | --- | --- |
| Turul on Tokio and plain Tokio 1.55.0 | `event_interval` 61, adaptive `global_queue_interval` | both in {7, 31, 61, 127}; the best one or two frozen |
| Turul Native | the reference executor | `worker-local`, `-watched`, `-handoff`, by driver, turn length and admission |

Only stable Tokio settings; unstable ones, if run, are labelled apart. The two are set by environment variables that the
`tuning` feature of `turul-rt-tokio` reads, which is off by default and for measurement.

## Ownership and dependencies

Everything over a socket belongs to `turul-http`, whose harness (`benchmarks/rpc`, `ceiling.py mixed`) is extended for
`agent`. `turul-rt` owns this document, the in-process `catalog` and `skills` cells, the Tokio settings and the runtime
causes. Neither reruns the other's results.

Domain libraries gain no runtime dependency; only unpublished harnesses depend on them, at pinned versions. The catalog
needs Rust 1.95 and this workspace's minimum is 1.94, so its cells go in a workspace of their own. Unverified: that the MCP
0.4 and A2A type crates are published and that their normal dependency graphs are free of Tokio; otherwise recorded JSON is
used.

## Baseline findings

`benchmarks/agent-workloads`, a workspace of its own, times the library operations with no runtime. It reads the sibling
checkouts in place in place of copying fixtures, so a figure belongs to the commits it was taken at:
`turul-agent-skills` 104bc8d, `turul-agent-card` bf6432c. The table is one run on the M5 Max host, printed and not kept as raw output;, six skills, a 2,606-byte
catalog of three entries; repeated figures are medians of 2,000.

| Operation | First | Repeated |
| --- | --- | --- |
| Discover six skills (file system) | 0.6 ms | 0.26 ms |
| Validate a skill directory (file system) | 21 us | 13 us |
| Parse a skill | 3.3 us | 3.0 us |
| Activate a skill | 30 us | 9.5 us |
| List six skills for a prompt | 12 us | 2.3 us |
| Parse the catalog | 21 us | 13 us |
| Validate the catalog | 40 us | 9.0 us |
| Generate and canonicalise a catalog of the six | 53 us | 4.4 us |

"First" is the first call in a process, with whatever the operating system already holds of the files; it is not a cold
disk, and the very first discovery after the skills had not been read for a while took 4.7 ms. No gate builds or lints this
workspace. What these suggest, to be confirmed under load and not acted on in this phase: discovery is the only operation long
enough to hold a worker (0.26 ms, and more the first time), so it belongs off the runtime's workers or should be cached;
the rest are far below a worker's turn.

Still to build: the example application that runs these together on a runtime, with discovery on a thread of its own, and
the HTTP workload with `turul-http`.

## Order

1. This document.
2. The current scheduler experiments finish.
3. Tokio settings in the facade's Tokio backend for measurement (approved).
4. Runtime-only `catalog` and `skills` cells.
5. `agent` over HTTP, with `turul-http`.
6. Repeated on Linux after parking.
7. The real A2A and MCP servers, at migration.
