# What an allocation costs a spawn on Tokio, oats, 2026-12-26

Linux, Ryzen 9 9900X, 6 workers on one core die, tokio 1.55.0. `main.rs` (build it as its own package from
`Cargo.toml.txt`) adds to plain Tokio's spawn, one at a time, what a wrapped spawn adds. `alloc.tsv`: three runs each
with glibc's allocator; medians below. The jemalloc figures for it are one run each. `harness.tsv`: the Turul and plain
harnesses of the message runs (`0f0518e`), `sched/.../inside/immediate/trivial`, three runs each with each allocator,
jemalloc loaded with `LD_PRELOAD`.

| Standalone, ns a spawn | glibc | jemalloc |
| --- | --- | --- |
| plain `tokio::spawn` | 125 | 105 |
| future boxed and erased | 317 | 108 |
| a shared record allocated | 323 | 124 |
| both | 463 | 117 |
| one count shared by all tasks, no allocation | 152 | not run |

| Harness, ns a task | spawn, glibc | spawn, jemalloc | join, glibc | join, jemalloc |
| --- | --- | --- | --- | --- |
| plain Tokio | 149 | 109 | 76 | 51 |
| Turul on Tokio | 614 | 183 | 55 | 44 |

With glibc the Turul process made about seven times as many context switches as the plain one (130,000 against
19,000, one run), which fits threads waiting on the allocator; that was not shown directly.
