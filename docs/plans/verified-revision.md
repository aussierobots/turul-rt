# Verified revision, 2026-12-20

The 18 gates of `scripts/ci-gates.sh` ran on a clean working tree at this revision and exited 0. The coverage table below ran on the same code; the tested tree is the committed one.

- Commit: `b57af82ba1c259bd078c163bbb084f41d0e00b5bf843be4d283ff49f4be041b3`
- Tree: `386cccec573950703c6fc4083b4d6f35270321738f9e98cb7dce4b47009167f9`
- Branch: `m1/runtime-contract`, local, not pushed
- Host: fig.local fig, Apple M5 Max, macOS 27.3
- Stable: rustc 1.100.1 (20ddd0171 2026-11-25); cargo 1.100.1 (3acc79c0c 2026-11-05)
- Nightly (Miri): rustc 1.102.0-nightly (781473635 2026-12-17)
- MSRV check: rustc 1.94.1 (e408947bf 2026-03-25)

The commit that adds this file changes only this file; `git diff b57af82ba1c259bd078c163bbb084f41d0e00b5bf843be4d283ff49f4be041b3 HEAD --stat` shows it.

## Gates (in run order)

- rustfmt (--check)
- build
- clippy (deny warnings)
- test
- clippy, tokio backend with the test clock
- test, tokio backend with the test clock
- test, HTTP transport checks on both backends
- minimum supported Rust version (1.94)
- wasm32-unknown-unknown
- wasm32-wasip2
- cargo-deny
- examples
- loom models
- miri
- safe Rust policy
- crate independence
- tokio check self-test (both paths)
- tokio guarantees

## Coverage (`scripts/coverage.sh`)

| Crate | Regions | Functions | Lines |
| --- | --- | --- | --- |
| turul-http | 96.1% | 94.8% | 95.9% |
| turul-rt | 98.4% | 100.0% | 98.4% |
| turul-rt-fixtures | 0.0% | 0.0% | 0.0% |
| turul-rt-macros | 73.1% | 100.0% | 77.4% |
| turul-rt-native | 92.9% | 97.0% | 95.1% |
| turul-rt-tokio | 93.4% | 96.2% | 97.3% |
| turul-sse | 95.8% | 89.5% | 96.3% |

## Soaks (30 minutes each, run one at a time, release builds of this revision)

| Backend | Requests | Errors | Connect errors | Live handlers | RSS settled | RSS end | Growth | Peak TIME_WAIT |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| tokio | 346,162,943 | 0 | 0 | 0 | 25,328 KiB | 26,240 KiB | 1.036x | 1,909 |
| native | 220,288,790 | 0 | 0 | 0 | 23,072 KiB | 24,384 KiB | 1.057x | 1,921 |

The soak harness of this revision does not check the status or body of a GET, an event stream that ends early, a disconnect that fails to connect, or an unreadable resident size, so these results show no counted error and no leak, not that every response was correct. The harness is to be corrected before the soaks are repeated.

## Benchmarks (5 runs of the runtime-contract workloads, 6 workers; 3 runs of the concurrency harness)

Raw logs: `benchmarks.log` beside the builds, not tracked; summaries are the tracked `.tsv` files under `benchmarks/`. At 1,000 simultaneously started active clients the native backend reported connection errors in every run (96, 118 and 275 over about 1.5 M requests) and the tokio backend none. The cause is not established (see `decisions-for-nick.md`). At 100 and 500 active clients the native backend's higher throughput follows from its 5 ms sleep resolving in about 5 ms against about 6.9 ms on tokio, not from faster request handling.

This is the frozen baseline for the performance investigation: later work compares against it.
