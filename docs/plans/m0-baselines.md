# M0b: tokio baselines

ADR-001 milestone M0, second half. Scope: tokio microbenchmarks on this host in multi-thread and current-thread flavours, then the framework workloads (see the status at the end). Inventories and dependency audit are in [m0-inventory.md](m0-inventory.md). Harness and reproduce commands: [`benchmarks/m0/README.md`](../../benchmarks/m0/README.md).

## Host and method

<!-- BEGIN GENERATED: env -->
| key | value |
|---|---|
| os | macOS 27.3 |
| kernel | Darwin 27.3.0 arm64 |
| cpu | Apple M5 Max |
| logical_cpus | 18 |
| performance_cores | 6 |
| memory_bytes | 68719476736 |
| rustc_stable | rustc 1.100.1 (20ddd0171 2026-11-25) |
| rustc_nightly | rustc 1.102.0-nightly (781473635 2026-12-17) |
| cargo_stable | cargo 1.100.1 (3acc79c0c 2026-11-05) |
<!-- END GENERATED: env -->

- Harness: `benchmarks/m0/tokio-baseline/`, a standalone crate pinned to tokio 1.54.1 and tokio-util 0.7.20, the versions in turul-a2a's lock. Multi-thread uses 6 worker threads, the host's performance-core count. Current-thread uses one thread.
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

## Framework workloads

Not started. Planned: turul-a2a `echo-agent` and an MCP 2026-07-28 example server, built in release in their clones, driven with a fixed-concurrency HTTP load tool, in multi-thread and current-thread (a one-line `flavor = "current_thread"` change applied to the clone, recorded by the script). Workloads follow ADR-001: A2A agent card, send, get, cancel; MCP `tools/list` and `tools/call`.

## Lambda

Not started. The local path is `cargo lambda` (installed on this host). Docker is not used. The `cargo lambda` local emulator is not the Lambda runtime: it does not reproduce runtime initialisation or cold starts, so Lambda figures from it are invocation-path measurements only and must be labelled that way.

## Differences from ADR-001

None so far. The M0b numbers are a baseline for M1 comparisons on this host; they do not change any ADR-001 decision.
