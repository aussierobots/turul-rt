# Verified revision, 2026-12-20

The 18 gates of `scripts/ci-gates.sh` ran on a clean working tree at this revision and exited 0. The coverage table below ran on the same code; the tested tree is the committed one.

- Commit: `bc5652d02a5c2b6d9e6757578a6617e4992248334c3ea9ed384ced517d0c800a`
- Tree: `47e1b3b05e5367006c627dd250b149053fbf19789e519883e29874808b0dbfc4`
- Branch: `m1/runtime-contract`, local, not pushed
- Host: fig.local fig, Apple M5 Max, macOS 27.3
- Stable: rustc 1.100.1 (20ddd0171 2026-11-25); cargo 1.100.1 (3acc79c0c 2026-11-05)
- Nightly (Miri): rustc 1.102.0-nightly (781473635 2026-12-17)
- MSRV check: rustc 1.94.1 (e408947bf 2026-03-25)

The commit that adds this file changes only this file; `git diff bc5652d02a5c2b6d9e6757578a6617e4992248334c3ea9ed384ced517d0c800a HEAD --stat` shows it.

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
| turul-http | 96.1% | 95.6% | 96.2% |
| turul-rt | 98.4% | 100.0% | 98.4% |
| turul-rt-fixtures | 0.0% | 0.0% | 0.0% |
| turul-rt-macros | 73.1% | 100.0% | 77.4% |
| turul-rt-native | 92.9% | 97.0% | 95.1% |
| turul-rt-tokio | 93.4% | 96.2% | 97.3% |
| turul-sse | 95.8% | 89.5% | 96.3% |

Not re-run at this revision: the 30-minute soaks and the benchmarks (run at `225ce09`; see status-2026-12.md).
