# Mixed compute

**Experimental.** For a server whose quick requests (status, cancellation, listing) run beside handlers that compute for milliseconds, as tool calls often do.

There are two separate things to set, and they can be used together or alone.

| | What it does | Needs the work marked `Cpu` |
| --- | --- | --- |
| The `mixed-compute` profile | the shared workers look at their sockets every few tens of microseconds of work | no |
| Compute workers | computing runs on threads of its own | yes |

## The profile

```rust
#[turul_rt::main(profile = "mixed-compute")]
async fn main() {
    // Your server.
}
```

```bash
TURUL_RT_NATIVE_PROFILE=mixed-compute cargo run -p example-workload-guides
```

It does not interrupt a computation: a handler that computes for 10 ms without awaiting still holds its worker for 10 ms. It shortens how long *other* work then waits.

## Compute workers

Compute workers run only tasks spawned as `Cpu`. The handler spawns the computation and awaits it; spawned on the request's scope, it is cancelled with the request.

```rust
use turul_rt::TaskClass;
use turul_rt::prelude::*;

#[turul_rt::main(worker_threads = 4, profile = "mixed-compute", compute_workers = 2)]
async fn main() -> Result<(), JoinError> {
    let request = RuntimeHandle::current().scope();
    let answer = request
        .task()
        .class(TaskClass::Cpu)
        .spawn(async { (1..=1_000u64).sum::<u64>() });
    assert_eq!(answer.await?, 500_500);
    Ok(())
}
```

In an HTTP handler the scope is the request's: see [turul-http](https://github.com/aussierobots/turul-http).

```bash
TURUL_RT_NATIVE_PROFILE=mixed-compute TURUL_RT_NATIVE_COMPUTE_WORKERS=1 cargo run -p example-workload-guides
```

**The cost is computing capacity.** Computing then has only those threads. In one measurement held to four processors, with more computing offered than they could do, two compute workers about halved the computing completed while short and control requests stayed quick ([compute separation](../../benchmarks/runtime-contract/traces/compute-separation/README.md)). Within capacity they gained nothing on the MCP-shaped load ([overload](../../benchmarks/runtime-contract/traces/overload/README.md)).

## Calls that block

A synchronous database driver, file system call or vendor SDK holds its thread until it returns. Give it to `spawn_blocking`, which runs it on a thread kept for such work, on either backend. Spawned on the request's scope, a call still waiting is dropped with the request.

```rust
use turul_rt::prelude::*;

#[turul_rt::main(max_blocking_threads = 16, max_waiting_blocking_jobs = 32)]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let request = RuntimeHandle::current().scope();
    let read = request.spawn_blocking(|| std::fs::read_to_string("Cargo.toml"))?;
    assert!(read.await??.contains("[package]"));
    Ok(())
}
```

```bash
TURUL_MAX_BLOCKING_THREADS=8 TURUL_BLOCKING_SHUTDOWN_GRACE_MS=5000 cargo run -p example-workload-guides
```

| Setting | Attribute | Variable | Default |
| --- | --- | --- | --- |
| Jobs running at once | `max_blocking_threads` | `TURUL_MAX_BLOCKING_THREADS` | 64 |
| Jobs waiting beyond those | `max_waiting_blocking_jobs` | `TURUL_MAX_WAITING_BLOCKING_JOBS` | 256 |
| How long an idle thread is kept | `blocking_idle_timeout_ms` | `TURUL_BLOCKING_IDLE_TIMEOUT_MS` | 10 s |
| How long shutdown waits for running jobs | `blocking_shutdown_grace_ms` | `TURUL_BLOCKING_SHUTDOWN_GRACE_MS` | 30 s |

The builder has methods of the same names, without `_ms` and taking a `Duration`. **The defaults are provisional and not measured.** Raise the threads where many slow calls must be in progress at once.

- Spawn on a scope when the job is for one request. `RuntimeHandle::spawn_blocking` has no owner, so its waiting job still runs after the request is gone. In a handler, `RuntimeHandle::current().scope()` is dropped with the handler and takes its waiting jobs with it.
- A job beyond the running and waiting ones is refused at once with `SpawnBlockingError::Full`: answer the caller that the server is busy.
- A cancelled waiting job's closure is dropped on a blocking thread. If cancellations outrun those threads, a later `spawn_blocking` call drops the backlog itself, so do not call it holding a lock such a drop needs.
- A job that has started cannot be stopped. To let it stop itself, give it a `ScopeHandle` and have it look at `is_cancelled` between steps.
- Shutting down waits for running jobs up to the grace and then leaves them running; it cannot end them. On Tokio there is one wait for everything: `shutdown_timeout` bounds Tokio's own blocking work and the destructors of pending tasks too, and a plain drop with no job running waits for Tokio's own blocking work without limit.
- A job that waits for another job can wait for ever when every thread is taken.
- On Tokio, its own name lookups and file operations, and your own `tokio::task::spawn_blocking`, are not counted by these limits. Native resolves names apart from blocking jobs.
- A job that must stay on its thread has no portable form. On Tokio alone, `turul_rt_tokio::block_in_place` runs it there and has another thread take over the worker's other work; the calling task cannot be cancelled meanwhile, and the job counts against no limit.
- WebAssembly has no threads for it: `spawn_blocking` returns `Unsupported`.

## Lending and control workers

- `compute_lending(n)` lets up to `n` idle shared workers run waiting computations while every compute worker is busy. It must be fewer than the shared workers.
- `control_workers(n)` starts workers that run only `Control` tasks, so that one can run while every other worker is held.

```rust
use turul_rt::Runtime;

fn main() -> std::io::Result<()> {
    let runtime = Runtime::builder()
        .worker_threads(4)
        .compute_workers(1)
        .compute_lending(2)
        .control_workers(1)
        .build()?;
    runtime.block_on(async {});
    Ok(())
}
```

```bash
TURUL_RT_NATIVE_CONTROL_WORKERS=1 cargo run -p example-workload-guides
```

Both are built and tested; what they are worth has not been established.

## What was measured

**Provisional.** These results are from application loads whose streamed requests did not stream ([what happened](../plans/performance-investigation.md#defect-the-agent-loads-never-streamed-found-2026-12-28)). None of them, the advantages included, is established until it is confirmed on corrected loads.

Selected by name and compared with Tokio at its defaults, the profile met every limit on an MCP-shaped load at both rates and on the combined load at the higher rate ([the three comparisons](../../benchmarks/runtime-contract/traces/named-profiles/README.md#the-three-comparisons)). That is not a comparison with a tuned Tokio. The profile's setting was confirmed over ten rounds on an MCP-shaped load. Against the best Tokio arrangement measured, control latency was ahead at the higher load and behind at the lower one, and it **did not qualify**, nor did it when selected by name ([named profiles](../../benchmarks/runtime-contract/traces/named-profiles/README.md)). Past the rate the server can carry it did markedly worse than Tokio on the control requests of a few busy connections ([qualification](../../benchmarks/runtime-contract/traces/qualification/README.md), [busy connections](../../benchmarks/runtime-contract/traces/busy-connection-waits/README.md)).

The HTTP side of this guide: [turul-http, mixed-compute](https://github.com/aussierobots/turul-http/blob/main/docs/workloads/mixed-compute.md).
