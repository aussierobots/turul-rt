# turul-rt

The runtime an application starts and uses. It re-exports the contract (`turul-rt-core`), and adds `Runtime::builder()`, `#[turul_rt::main]`, sockets and the choice among backends.

```rust
use turul_rt::prelude::*;

#[turul_rt::main(worker_threads = 4)]
async fn main() -> std::io::Result<()> {
    let listener = TcpListener::bind(([127, 0, 0, 1], 0).into()).await?;
    println!("listening on {}", listener.local_addr()?);
    RuntimeHandle::current().spawn(async {}).await.ok();
    Ok(())
}
```

## Configuration

Nothing has to be configured: `#[turul_rt::main]` starts Turul Native with a worker for each processor. Which settings to try for a kind of server, and what has been measured, is in the [workload guides](https://github.com/aussierobots/turul-rt/blob/main/docs/workloads/README.md); this section is the reference.

Features make backends available (`native`, on by default, and `tokio`); they add to one another and choose nothing. What code says comes first, then the environment, then the default. A setting of the backend in use that cannot apply is an error. One that only another backend takes (a scheduler, driver, turn and the like, or `native::Options`) is ignored, a profile named in code excepted, so that a program tuned for native runs on the others, WebAssembly included.

| Setting | In code | From the environment | Default |
|---|---|---|---|
| Backend | `backend("tokio")`, `#[turul_rt::main(backend = "tokio")]` | `TURUL_BACKEND` | `native`; a backend that is not in the build is an error, and none stands in for it |
| Worker threads | `worker_threads(4)`, or `current_thread()` | | one for each processor |
| Places for reserved work at once, for each runtime, on every backend | `max_reserved_tasks(n)`, `#[turul_rt::main(max_reserved_tasks = n)]` | `TURUL_MAX_RESERVED_TASKS` | no limit |
| Blocking jobs running at once, on every backend with threads | `max_blocking_threads(n)`, `#[turul_rt::main(max_blocking_threads = n)]` | `TURUL_MAX_BLOCKING_THREADS` | 64 |
| Blocking jobs waiting beyond those | `max_waiting_blocking_jobs(n)`, `#[turul_rt::main(max_waiting_blocking_jobs = n)]` | `TURUL_MAX_WAITING_BLOCKING_JOBS` | 256 |
| How long an idle blocking thread is kept | `blocking_idle_timeout(..)`, `#[turul_rt::main(blocking_idle_timeout_ms = n)]` | `TURUL_BLOCKING_IDLE_TIMEOUT_MS` | 10 seconds |
| How long shutdown waits for running blocking jobs | `blocking_shutdown_grace(..)`, `#[turul_rt::main(blocking_shutdown_grace_ms = n)]`, or `Runtime::shutdown_timeout` | `TURUL_BLOCKING_SHUTDOWN_GRACE_MS` | 30 seconds |
| Native profile (experimental) | `profile("io-responsive")`, `#[turul_rt::main(profile = "io-responsive")]`, or `native::Options::profile` | `TURUL_RT_NATIVE_PROFILE` | none: the general-purpose default |
| Native scheduler | `scheduler("worker-local")`, or `native::Options::scheduler` | `TURUL_RT_NATIVE_CANDIDATE` | `worker-local-handoff` |
| Native reactor driver | `driver("reactor")`, or `native::Options::driver` | `TURUL_RT_NATIVE_DRIVER` | `mio-few` with worker threads on Unix, otherwise `reactor` |
| Native turn | `turn("adaptive:250")`, or `native::Options::turn` | `TURUL_RT_NATIVE_TURN` (`adaptive:1000`, `elapsed:1000`, `tasks:200`) | adaptive, one millisecond |
| Native admission from the shared queue | `admit_shared(false)`, or `native::Options::admit_shared` | `TURUL_RT_NATIVE_YIELDED` (`admit-shared`, `own`) | on wherever it applies |
| Native woken tasks ahead of yielded ones | `fresh_first(8)`, or `native::Options::fresh_first` | `TURUL_RT_NATIVE_FRESH_FIRST` (how many) | none: a worker takes its tasks in turn; `worker-local-handoff` only |
| Native `mio-few` and `mio-few-share` watcher period | `watch_period(..)`, or `native::Options::watch_period` | `TURUL_RT_NATIVE_WATCH` (microseconds) | one millisecond |
| Native `mio` drivers, events a busy worker takes in one look | `busy_events(32)`, or `native::Options::busy_events` | `TURUL_RT_NATIVE_BUSY_EVENTS` | as many as a wait takes (1024) |
| Native `mio-few` and `mio-few-share` wake-up after a full bounded look | `busy_wake(false)`, or `native::Options::busy_wake` | `TURUL_RT_NATIVE_BUSY_WAKE` (`yes`, `no`) | `yes` |
| Native stealing half a queue | `steal_half(true)`, or `native::Options::steal_half` | `TURUL_RT_NATIVE_STEAL` (`one`, `half`) | `half`; schedulers whose workers steal only |
| Native next-task slot: what a running task spawns or wakes is run by its worker before its queue | `next_task_slot("shared")`, or `native::Options::next_task_slot` | `TURUL_RT_NATIVE_NEXT_TASK_SLOT` (`shared`, `private`) | the scheduler's own, if it has one; `worker-local` and `worker-local-handoff`, `private` the second only. A `private` slot is not taken by idle workers: what is in it waits for the running poll |
| Native newest task takes the slot | `next_task_newest(true)`, or `native::Options::next_task_newest` | `TURUL_RT_NATIVE_NEXT_TASK_NEWEST` (`yes`, `no`) | `no`; where there is a slot |
| Native name lookups under way at once, for each runtime | `max_dns_lookups(64)`, or `native::Options::max_dns_lookups` | `TURUL_RT_NATIVE_MAX_DNS_LOOKUPS` | 64 |
| Native name lookups waiting for one of those | `max_waiting_dns_lookups(n)`, or `native::Options::max_waiting_dns_lookups`; one over it fails | `TURUL_RT_NATIVE_MAX_WAITING_DNS_LOOKUPS` | no limit |
| Native workers for `TaskClass::Cpu` tasks, beside the worker threads | `compute_workers(1)`, or `native::Options::compute_workers` | `TURUL_RT_NATIVE_COMPUTE_WORKERS` | none: such tasks run with the rest |
| Native workers for `TaskClass::Control` tasks, which run nothing else | `control_workers(1)`, or `native::Options::control_workers` | `TURUL_RT_NATIVE_CONTROL_WORKERS` | none: such tasks run with the rest |
| Native idle workers lent to waiting `Cpu` tasks | `compute_lending(2)`, or `native::Options::compute_lending`; fewer than the workers, and only with compute workers | `TURUL_RT_NATIVE_COMPUTE_LENDING` | none |
| Native `mio-few` and `mio-few-share` second wake-up | `summon("any")`, or `native::Options::summon` | `TURUL_RT_NATIVE_SUMMON` (`never`, `several`, `any`) | `several` |
| Tokio event interval | `tokio_event_interval(7)` | `TURUL_RT_TOKIO_EVENT_INTERVAL` | tokio's own |
| Tokio global queue interval | `tokio_global_queue_interval(31)` | `TURUL_RT_TOKIO_GLOBAL_QUEUE_INTERVAL` | tokio's own |
| Tokio events a busy worker takes in one look | `tokio_busy_events(32)` | `TURUL_RT_TOKIO_BUSY_EVENTS` | tokio's own |
| Tokio eager driver hand-off (`--cfg tokio_unstable`) | `tokio_eager_driver_handoff(true)` | `TURUL_RT_TOKIO_EAGER_DRIVER_HANDOFF` | tokio's own |
| Tokio LIFO slot (`--cfg tokio_unstable` to turn it off) | `tokio_lifo_slot(false)` | `TURUL_RT_TOKIO_DISABLE_LIFO_SLOT` | tokio's own |

The Tokio variables fill what code leaves unset, as the native ones do; the last two take `1`. A program that uses `turul-rt-tokio` directly sets the same with `turul_rt_tokio::Options`.

To turn work away before acting on it, reserve a place for it and spawn the work holding the place. The place is free again once that future is destroyed, however it ends. `spawn` itself is never counted or refused, so only work that reserves is bounded. A handler that computes without yielding in its own task never holds more places than there are workers, so the limit bounds only work that waits or is spawned. A task scope can carry a limit of its own, `handle.scope().max_reserved_tasks(n)`.

```rust,ignore
let Ok(place) = handle.try_reserve() else {
    return refuse(request);
};
scope.spawn(place.hold(serve(request)));
```

A profile is a complete set of the native settings for what an application is for. For each setting the first of these decides: code that sets it, the profile named in code, its variable, the profile that the environment names, the default. So no variable changes a profile named in code. Naming one in code on a runtime that is not on native is an error, unlike the other native settings; a program that names none runs anywhere, and other backends do not read `TURUL_RT_NATIVE_PROFILE`.

Every profile is experimental: none has qualified, and none is recommended over the default. Try one against your own load before keeping it. While the crate is unpublished, what a name holds may change.

| Profile | For | Watch for |
|---|---|---|
| `balanced` | no particular shape | the default settings, by name |
| `mixed-compute` | requests beside handlers that compute for milliseconds | |
| `io-responsive` | requests and long-lived streams with little computation | |

```rust,ignore
#[turul_rt::main(profile = "io-responsive")]
async fn main() {
    serve().await;
}
```

A profile sets how the workers schedule and nothing else: it starts no compute or `Control` workers and sets no limit. Those act only on work your application has marked, by the class it spawns a task with or the place it reserves, so set them beside the profile once it does.

A setting given beside a profile overrides that part of it, as in `#[turul_rt::main(profile = "mixed-compute", compute_workers = 2)]`. The settings each name stands for are in [ADR-009](https://github.com/aussierobots/turul-rt/blob/main/docs/adr/ADR-009-executor-scheduling-policy.md) D12.

`#[turul_rt::main]` takes, under the method's name, every one of these that the builder has a method for, such as `#[turul_rt::main(turn = "adaptive:250")]` (the watcher period is `watch_period_us`). The native settings are experimental. The `reference` scheduler takes no turn or admission setting and uses the `reactor` driver unless told otherwise. The [`native-scheduling`](https://github.com/aussierobots/turul-rt/blob/main/examples/native-scheduling/src/main.rs) example runs what follows with more of them set.

```rust
use turul_rt::native::{Driver, Options, Turn};
use turul_rt::Runtime;

fn main() -> std::io::Result<()> {
    let runtime = Runtime::builder()
        .worker_threads(4)
        .native(Options::new().driver(Driver::Reactor).turn(Turn::Tasks(200)))
        .build()?;
    runtime.block_on(async {});
    Ok(())
}
```

## TCP options

The sockets a `Net` makes have TCP keepalive on, on connections it opens and on those its listeners accept, so an idle connection whose other end has gone ends in an error in place of staying open. `Net::with_tcp` changes or removes each setting, for one client by giving it that `Net` and for one server by binding with it; `TcpStream::tcp_options` reads back what a socket has.

| `TcpOptions` field | Default |
| --- | --- |
| `keepalive` | idle 15 s, then every 15 s, ending after 3 unanswered probes |
| `connect_user_timeout` | 30 s |
| `accept_user_timeout` | none |

```rust,ignore
let net = runtime.net().with_tcp(TcpOptions { accept_user_timeout: Some(Duration::from_secs(60)), ..Default::default() });
```

- A user timeout ends a connection whose sent data goes unacknowledged or cannot be sent for that long, including to a live peer that has stopped reading. Set it on accepted connections only where no reader may stall that long.
- It exists on Linux, Android and Fuchsia only. Where set, it also decides when unanswered probes end a connection, so on Linux an idle connection to a vanished peer ends after about 30 s by default, and elsewhere after about 60 s. An accepted connection with data unacknowledged by a vanished peer waits for the system's retransmission to give up, which on Linux is about 15 minutes.
- Platforms that cannot set the probe interval or count use their own. Neither setting covers the time taken to connect.
- Sockets not made through a `Net` (a backend's own `net` module, or another library's) get none of this. WebAssembly has no sockets.

## WebAssembly

The same manifest line and imports build for the browser (`wasm32-unknown-unknown`) and WASI preview 2 (`wasm32-wasip2`), on the backend `wasm`, with no feature to set. There the host's event loop runs everything:

- There are no worker threads, scheduler or sockets. Asking for worker threads is an error when the runtime is built, a scheduler or other setting of another backend is ignored (a profile named in code is an error), and binding or connecting a socket fails.
- In a browser `main` returns before its body has run, and there is no `block_on`. An `Err` from `main` is reported as an unhandled rejection.
- A panic in a task ends the program; no join reports it.
- A WASI build depends on `wstd` and `wstd-macro`, offered only under `Apache-2.0 WITH LLVM-exception`. A licence check such as `cargo deny` needs to allow it for those two.

Libraries and backends depend on `turul-rt-core`, not on this crate.

Part of [turul-rt](https://github.com/aussierobots/turul-rt/blob/main/README.md). Design: [ADR-013](https://github.com/aussierobots/turul-rt/blob/main/docs/adr/ADR-013-runtime-facade-and-bootstrap.md). Pre-release; not published (`publish = false`).
