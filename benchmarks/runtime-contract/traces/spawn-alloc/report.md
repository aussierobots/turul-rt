# What an allocation costs a spawn on Tokio, oats, 2026-12-26

Linux, Ryzen 9 9900X, 6 workers on one core die, tokio 1.55.0. `main.rs` (build it as its own package from `Cargo.toml.txt`) adds to plain Tokio's spawn, one at a time, two things a
wrapped spawn adds: the boxed future and a shared record. It is a model, not the wrapper: its record is freed by the
worker alone, where the wrapper's is freed by whichever of task and handle ends last, and it leaves out the runtime
handle, the panic catch, the abort check and waker registration. `alloc.tsv`: three runs each with glibc's allocator;
medians below. `harness.tsv`: the Turul and plain harnesses of the message runs (`0f0518e`),
`sched/.../inside/immediate/trivial`, three runs each with each allocator, jemalloc loaded with `LD_PRELOAD`.

| Standalone, glibc | ns a spawn |
| --- | --- |
| plain `tokio::spawn` | 125 |
| future boxed and erased | 317 |
| a shared record allocated | 323 |
| both | 463 |
| one count shared by all tasks, no allocation | 152 |

| Harness, ns a task | spawn, glibc | spawn, jemalloc | join, glibc | join, jemalloc |
| --- | --- | --- | --- | --- |
| plain Tokio | 149 | 109 | 75 | 51 |
| Turul on Tokio | 614 | 183 | 55 | 44 |

With glibc the Turul process made about seven times as many context switches as the plain one (130,000 against
19,000, one run), which fits threads waiting on the allocator; that was not shown directly.
