# Configuring for a workload

Nothing needs configuring: `#[turul_rt::main]` starts the native backend with a worker for each processor. These guides are for an application that has a reason to set more.

**What you set beyond the default is experimental.** No named profile has met every limit against an equally tuned Tokio, so none is recommended over the default; each is there for you to try on your own load. In campaigns that are now provisional, because their loads never streamed, `mixed-compute` met every limit against Tokio with its own defaults on an MCP-shaped load and on the higher rate of a combined one, which is a different question ([the three comparisons](../../benchmarks/runtime-contract/traces/named-profiles/README.md#the-three-comparisons)). The measurements behind these guides are of synthetic servers on one Linux machine, not of real agent applications.

## Which guide

| Your server | Try | Guide |
| --- | --- | --- |
| has no particular shape, or you have not measured it | nothing, or `balanced` | [The general default](balanced.md) |
| answers small requests beside handlers that compute for milliseconds | `mixed-compute` | [Mixed compute](mixed-compute.md) |
| answers short asynchronous requests and holds streams open | the default first, then `io-responsive` | [I/O responsive](io-responsive.md) |
| sends events over long-lived streams | | [Streaming](streaming.md) |
| can be offered more than it can carry | limits on reserved work | [Overload](overload.md) |
| stops work when a request or an agent ends | task scopes | [Cancellation](cancellation.md) |

For HTTP and server-sent events see [turul-http](https://github.com/aussierobots/turul-http), and for JSON-RPC [turul-rpc](https://github.com/aussierobots/turul-rpc).

## Three things a program can say

| | It says | For example | Who says it |
| --- | --- | --- | --- |
| Task class | what kind of work a task is | `handle.task().class(TaskClass::Cpu)` | a framework where it dispatches; an application may override |
| Profile | how the shared workers schedule | `profile = "mixed-compute"` | the application |
| Resources and limits | workers for a class, places for reserved work, blocking threads | `compute_workers = 2`, `max_reserved_tasks = 1000`, `max_blocking_threads = 64` | the application |

They are separate. A profile starts no extra workers and sets no limit.

## Task classes

| Class | For | What the native backend does with it |
| --- | --- | --- |
| `User` | ordinary asynchronous work; what an unnamed spawn gets | runs it on the shared workers |
| `Control` | cancellation, status and the protocol's own traffic | runs it on its own workers if `control_workers` is set, otherwise with the rest |
| `Cpu` | work that computes for long between awaits | runs it on compute workers if `compute_workers` is set, otherwise with the rest |
| `Blocking` | work that blocks its thread | runs it with the rest, so **it isolates nothing**: put synchronous work through [`spawn_blocking`](mixed-compute.md#calls-that-block) |

A class is the task's own: what that task spawns is `User` unless it says otherwise. `handle.schedules(class)` says whether the runtime treats a class apart. The Tokio and WebAssembly backends run every class alike.

```rust
use turul_rt::TaskClass;
use turul_rt::prelude::*;

#[turul_rt::main(worker_threads = 4, compute_workers = 1)]
async fn main() -> Result<(), JoinError> {
    let handle = RuntimeHandle::current();
    assert!(handle.schedules(TaskClass::Cpu));

    let total = handle.task().class(TaskClass::Cpu).spawn(async { (1..=1_000u64).sum::<u64>() });
    assert_eq!(total.await?, 500_500);
    Ok(())
}
```

**Automatic classification is planned, not built.** The intention is that the A2A and MCP frameworks classify each operation where they dispatch it, with overrides for an application and for a single tool or skill, so that applications need not name classes. [turul-a2a](https://github.com/aussierobots/turul-a2a) and [turul-mcp-framework](https://github.com/aussierobots/turul-mcp-framework) do not use this runtime yet. Today the application names the class itself; an HTTP handler does it on its request's scope.

## Scheduling in a paragraph

Each worker has a queue of its own, and an idle worker is woken for waiting work. A task runs until it next awaits: the scheduler never interrupts it, so a handler that computes without awaiting holds its worker for that long. A *turn* bounds how long a worker runs tasks before it looks at its sockets again; shorter turns answer the network sooner and can cost CPU. That is what the profiles change. Compute workers, and lending idle workers to them, are how long computations are kept from holding the workers that serve I/O ([mixed compute](mixed-compute.md)).

## What wins when settings disagree

1. What the code says, in `#[turul_rt::main]` or the builder.
2. Then the environment (`TURUL_…` variables).
3. Then the default.

A profile is a set of values beneath these:

- **Named in code, it is complete.** No `TURUL_RT_NATIVE_…` variable then changes the runtime; a setting written beside it in code still overrides it.
- **Named by `TURUL_RT_NATIVE_PROFILE`,** other variables and code settings override its values.
- Named in code, it is an error on another backend or with no worker threads. Named by a variable, it is passed over there.

A setting of the backend in use that cannot apply is an error when the runtime is built. A setting that only another backend takes is ignored, so that a program set up for native still runs on the others.

```bash
TURUL_RT_NATIVE_PROFILE=mixed-compute cargo run -p example-workload-guides
TURUL_BACKEND=tokio cargo run -p example-workload-guides --features turul-rt/tokio
```

[`example-workload-guides`](../../examples/workload-guides/src/main.rs) is a small program that sets nothing in code, so these variables decide how it runs. Run the commands from a clone of the repository.

## The defaults

The native backend, a worker for each processor, no compute or `Control` workers, no limit on reserved work, and 64 name lookups at a time with no limit on those waiting. Every setting, with its variable and default, is in the [configuration reference](../../crates/turul-rt/README.md#configuration).

The HTTP side of these guides: [turul-http's workload guides](https://github.com/aussierobots/turul-http/blob/main/docs/workloads/README.md).
