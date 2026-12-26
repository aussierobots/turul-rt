# M0b: tokio baselines

ADR-001 milestone M0, second half. Scope: tokio microbenchmarks on this host in multi-thread and current-thread flavours, then the framework workloads (see the status at the end). Inventories and dependency audit are in [baseline-inventory.md](baseline-inventory.md). Harness and reproduce commands: [`benchmarks/baseline/README.md`](../../benchmarks/baseline/README.md).

## Host and method

Every result in this report is measured on **fig**, the first host (ADR-001 Platforms row). The table below is generated from `env.tsv`, which records the hostname, ComputerName and hardware model as well as the chip.

<!-- BEGIN GENERATED: env -->
| key | value |
|---|---|
| os | macOS 27.3 |
| kernel | Darwin 27.3.0 arm64 |
| hostname | fig.local |
| computer_name | fig |
| hw_model | Mac17,14 |
| cpu | Apple M5 Max |
| logical_cpus | 18 |
| performance_cores | 6 |
| memory_bytes | 68719476736 |
| rustc_stable | rustc 1.100.1 (20ddd0171 2026-11-25) |
| rustc_nightly | rustc 1.102.0-nightly (781473635 2026-12-17) |
| cargo_stable | cargo 1.100.1 (3acc79c0c 2026-11-05) |
<!-- END GENERATED: env -->

- Harness: `benchmarks/baseline/tokio-baseline/`, a standalone crate. The figures here were taken with tokio 1.54.1 and tokio-util 0.7.20, the versions then in turul-a2a's lock; it is now pinned to tokio 1.55.0, the version this repository locks. Multi-thread uses 6 worker threads, the host's performance-core count. Current-thread uses one thread.
- Each workload runs in 5 independent processes per flavour, each with its own warm-up. `run_micro.sh` drives the set; `analyse_micro.py` computes each run's median and p99, then the median across runs with a 95% bootstrap CI (10,000 resamples, fixed seed). The CI is over five runs, so it is approximate.
- Run on a quiet machine, with nothing else of this work running. The full set was run twice; the second set replaced the first after two harness fixes (noted below), so the numbers here come from one command.

## Microbenchmark results

<!-- BEGIN GENERATED: micro-summary -->
| workload | flavour | unit | runs | samples_per_run | median | ci95_low | ci95_high | p99 | p99_ci95_low | p99_ci95_high |
|---|---|---|---|---|---|---|---|---|---|---|
| broadcast_fanout | ct | deliveries_per_s | 5 | 17 | 4.72e+07 | 4.549e+07 | 4.786e+07 | 4.925e+07 | 4.632e+07 | 5.109e+07 |
| broadcast_fanout | mt | deliveries_per_s | 5 | 17 | 2.09e+08 | 2.005e+08 | 2.198e+08 | 2.378e+08 | 2.324e+08 | 2.427e+08 |
| cancel_latency | ct | us_to_observe | 5 | 200 | 17.6 | 17.27 | 18.56 | 31.25 | 27.48 | 31.66 |
| cancel_latency | mt | us_to_observe | 5 | 200 | 20.88 | 16.71 | 21.4 | 37.18 | 32.11 | 71.81 |
| idle_memory | ct | bytes_per_idle_task | 5 | 1 | 293.3 | 293.3 | 294.9 | 293.3 | 293.3 | 294.9 |
| idle_memory | mt | bytes_per_idle_task | 5 | 1 | 276.9 | 275.3 | 276.9 | 276.9 | 275.3 | 276.9 |
| mpsc_throughput | ct | msgs_per_s | 5 | 25 | 8.613e+06 | 8.573e+06 | 8.645e+06 | 8.756e+06 | 8.689e+06 | 8.831e+06 |
| mpsc_throughput | mt | msgs_per_s | 5 | 25 | 9.097e+06 | 9.024e+06 | 9.17e+06 | 9.517e+06 | 9.242e+06 | 9.773e+06 |
| runtime_init | ct | us | 5 | 200 | 1.542 | 1.208 | 1.667 | 2.628 | 2.417 | 2.793 |
| runtime_init | mt | us | 5 | 200 | 63.73 | 34.31 | 88.15 | 122 | 48.97 | 140.9 |
| spawn_join | ct | ns_per_task | 5 | 200 | 291.2 | 288.4 | 305.7 | 318.2 | 307.6 | 331.7 |
| spawn_join | mt | ns_per_task | 5 | 200 | 199.8 | 188 | 208 | 314.2 | 288.5 | 314.8 |
| timer_accuracy | ct | ms_late | 5 | 2000 | 1.513 | 1.262 | 1.514 | 1.534 | 1.518 | 1.544 |
| timer_accuracy | mt | ms_late | 5 | 2000 | 1.526 | 1.275 | 1.527 | 1.551 | 1.31 | 1.557 |
| wake_pingpong | ct | ns_per_roundtrip | 5 | 180 | 1.225e+04 | 1.198e+04 | 1.236e+04 | 1.264e+04 | 1.234e+04 | 1.314e+04 |
| wake_pingpong | mt | ns_per_roundtrip | 5 | 180 | 6896 | 6785 | 7011 | 7351 | 7094 | 7774 |
<!-- END GENERATED: micro-summary -->

Findings:

- **Multi-thread is faster for spawn/join, ping-pong, mpsc and broadcast** on this host. Spawn/join and ping-pong are the clearest gaps, and broadcast fan-out shows the largest (the multi-thread delivery rate is several times the current-thread one).
- **Current-thread is faster for runtime initialisation** by a wide margin, and slightly faster for cancellation observation. Runtime init is the one workload where the single-thread flavour is much cheaper to set up.
- **Timer lateness is about 1.5 ms over a 1 ms request** on this macOS host, in both flavours. The lateness moved between the two full sets (about 1.26 ms in the first, 1.5 ms in the second), so timer figures need more runs and a steadier host before they are used as a gate.
- **Idle tasks cost about 277 to 293 bytes each** on this host (`idle_memory`, one measured pass per process).
- The ADR's benchmark gate compares against tokio's best flavour per workload, so the table above is the reference for M1 comparisons, not a single headline number.

Harness fixes made during M0b, recorded here so the history is clear:

1. `idle_memory` took three passes per process. After the first pass the allocator reuses pages, so later passes read zero growth. The harness now takes one measured pass per process.
2. The first full set was discarded for that reason and re-run as a whole; no figure mixes the two sets.
3. After the runs, the request ids and the MCP client name in `run_frameworks.sh` and `run_lambda.sh` were renamed from `m0-load` to `baseline-load` to drop a milestone label from the scripts. The request bodies are six bytes longer than those measured; nothing was re-run.

## Framework workloads

turul-a2a `echo-agent` (0.2.16 at the pinned commit) and turul-mcp-framework `minimal-server` (2026-07-28 default lane), each built in release from a plain clone under `.inputs/`. Flavour changes only the server's `#[tokio::main]` attribute in the clone (multi-thread with six workers, or current-thread). Three independent runs per flavour; each run restarts the server, warms up, and measures 15 s at 50 connections with `oha` 1.17.0 on this host.

<!-- BEGIN GENERATED: framework-summary -->
| flavour | server | endpoint | runs | rps (median) | rps (min-max) | p50_ms (median) | p99_ms (median) | p99_ms (min-max) |
|---|---|---|---|---|---|---|---|---|
| mt | a2a | agent-card | 3 | 1.464e+05 | 1.46e+05-1.474e+05 | 0.3396 | 0.4421 | 0.4373-0.4447 |
| mt | a2a | message-send | 3 | 4.908e+04 | 4.77e+04-4.969e+04 | 0.9923 | 1.183 | 1.158-1.442 |
| mt | a2a | task-get | 3 | 1.39e+05 | 1.379e+05-1.402e+05 | 0.3589 | 0.4835 | 0.4614-0.4892 |
| mt | mcp | tools-list | 3 | 1.386e+05 | 1.383e+05-1.387e+05 | 0.3593 | 0.4578 | 0.4576-0.4618 |
| mt | mcp | tools-call | 3 | 1.383e+05 | 1.381e+05-1.394e+05 | 0.3594 | 0.4587 | 0.4535-0.4595 |
| ct | a2a | agent-card | 3 | 1.4e+05 | 1.365e+05-1.401e+05 | 0.3525 | 0.426 | 0.4243-0.608 |
| ct | a2a | message-send | 3 | 4.133e+04 | 4.122e+04-4.136e+04 | 1.173 | 1.54 | 1.538-1.549 |
| ct | a2a | task-get | 3 | 1.306e+05 | 1.296e+05-1.308e+05 | 0.3768 | 0.4782 | 0.459-0.5308 |
| ct | mcp | tools-list | 3 | 8.508e+04 | 8.19e+04-8.579e+04 | 0.4355 | 1.062 | 1.014-1.484 |
| ct | mcp | tools-call | 3 | 8.703e+04 | 8.609e+04-8.723e+04 | 0.4225 | 1.008 | 1.006-1.013 |
<!-- END GENERATED: framework-summary -->

Findings:

- **Multi-thread has higher throughput on every framework endpoint here.** Tail latency follows the same direction for the MCP endpoints, where current-thread p99 is roughly double the multi-thread p99. For the A2A agent card the two flavours' p99 are about the same, so no tail-latency claim is made for it.
- **Message send is the expensive A2A path** on both flavours (it creates a task each time); agent card and task get are cheap reads.
- Every request in the run returned HTTP 200 (success rate 1.0 in `framework-samples.tsv`). Message send creates tasks in memory and is not bounded by a store in this example.
- **The load generator shares the host.** `oha` runs on the same 18-core machine, so these figures measure the server and client together, not the server alone. They are a like-for-like comparison between flavours, not an absolute capacity figure.
- A2A task cancel is not measured: the echo agent has no cancellable task.

## Lambda: emulated on fig (cargo-lambda local emulator)

Every figure in this section is **emulated on fig**. Run through `cargo lambda watch` on fig (arm64, release, default flavour), not Docker and not AWS RIE. Three runs; each restarts the emulator; 15 s at 10 connections after a 5 s warm-up. `first_invocation_ms` is the first request after the emulator starts, which is **not** a cold start: it excludes runtime init on Lambda and is shown only as a label for the emulator path.

<!-- BEGIN GENERATED: lambda-summary -->
| server | endpoint | runs | first_invocation_ms (median) | rps (median) | rps (min-max) | p50_ms (median) | p99_ms (median) |
|---|---|---|---|---|---|---|---|
| mcp-lambda | tools-list | 3 | 3.446 | 8327 | 8168-8611 | 1.174 | 1.485 |
| a2a-lambda | agent-card | 3 | 13.95 | 9484 | 9436-9590 | 1.052 | 1.133 |
| a2a-lambda | message-send | 3 | 13.88 | 7315 | 7301-7334 | 1.355 | 1.512 |
<!-- END GENERATED: lambda-summary -->

Findings:

- **The emulator path is an order of magnitude slower than the direct servers** (about 8,000 to 9,500 requests per second against more than 100,000 for the same endpoint classes served directly). The emulator writes an INFO log line per request, which is part of this path, and it is not the Lambda service.
- Within the emulator the three endpoints are close together, so the request path, not the endpoint, dominates.
- These figures are emulated on fig and cannot be compared with Lambda's own cold-start or warm-invocation numbers.
- **The cold-start gate stays open.** ADR-001's Lambda gate (cold start and init time on arm64 and x86_64, at several memory sizes) is **not met** by this run. Closing it needs real Lambda, which needs the maintainer's explicit go-ahead; no AWS resource is used.

## Open items for M0b

- Lambda cold start, init time and memory: not measured (needs real Lambda; AWS is not used without the maintainer's go-ahead).
- Lambda on x86_64: not run (fig is arm64).
- Linux hosts: not provided. fig is the first host; Linux runs stay open until the maintainer approves a host.
- A2A task cancel: not measured.

## Differences from ADR-001

- **The baseline uses tokio's `full` feature set.** The microbenchmark harness and the framework workloads both run `full` tokio, which is the migration item in `adr-001-impact.md` ("Migration items found by M0"). An M1 backend that enables fewer features is a different build, so an M1 comparison must name its feature set.
- **The framework workloads ran the stateless MCP build with the reference lock** recorded in `baseline-inventory.md`. A2A numbers use turul-a2a's tracked lock.

The M0b numbers are a baseline for M1 comparisons on fig. They do not change any ADR-001 decision.
