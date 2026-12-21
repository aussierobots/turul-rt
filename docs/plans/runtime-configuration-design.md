# Runtime configuration: features, builders, macros and several backends in one application

Status: design for the maintainer, with the proposed ADR amendments. Nothing here beyond the candidate selector (below) is built. Every ADR stays Proposed.

## What exists

| Surface | Today |
| --- | --- |
| Choosing a backend | By dependency. An application depends on `turul-rt-tokio` or `turul-rt-native` and calls that crate's `Runtime::multi_thread(workers)` or `Runtime::current_thread()`. `turul-http` takes `rt-tokio` and `rt-native` features that only add that backend's `Listener` and `Connector`; they are additive, and the examples pick one with a `native` feature. No backend is a default. |
| Handles | `RuntimeHandle` is backend-erased. A task, a library and a test hold one and cannot tell which backend sits behind it. `RuntimeHandle::current()` follows the task being polled; `RuntimeHandle::set_default` sets the process default once. |
| Tests | `#[turul_rt::test(runtime = Type, start_paused, worker_threads = n)]`, where `Type: TestRuntime`. The native backend has no paused clock and says so. |
| Applications | There is no `#[turul_rt::main]` and no builder. A binary builds a `Runtime` and calls `block_on`. |
| Executor features of `turul-rt` | `executor` lends a first-party executor (`Backend::executor`, returning `Lent`); `reference-executor` lends an `async-executor` (`Backend::reference_executor`). Neither is on by default, neither builds on wasm32 or under loom, and a tokio user builds neither. |
| Candidate schedulers | `turul-rt-native` runs on `async-executor` unless its `candidates` feature is on, which adds the first-party executor in seven forms. `Candidate` names them and `Runtime::multi_thread_with` or the variable `TURUL_RT_NATIVE_CANDIDATE` chooses one when a runtime starts; `TURUL_RT_NATIVE_DRIVER` chooses how its workers wait. The feature is off by default and the reference is the default candidate. |

## Several backends in one application

This works by construction, and `crates/turul-http/tests/two_runtimes.rs` proves it in one process:

- A task on one runtime joins a task of the other, and each sees its own runtime as current while it runs and again after the join. A channel carries values between them.
- A task of one native runtime that drives another (`block_on` inside a task, on either flavour) sees the inner runtime inside and its own again after (`turul-rt-native/tests/runtime_context.rs`).
- A thread that is not a worker has no runtime current.

What the application still decides: `RuntimeHandle::set_default` accepts one handle for the process, so an application with two backends names which one is the default and passes the other as a handle, or sets none and passes both. A library never sets it.

Crate independence holds with several backends present: `turul-rt` names no backend, `turul-rt-native` names no tokio, `turul-rt-tokio` names no native crate, and `scripts/check-independence.sh` reads that from the resolved trees. A binary that depends on both pulls both, which is the application's choice.

## Candidate selection while the evidence is gathered

The reference stays the default until a measured comparison selects another (ADR-009). The candidates are chosen when a runtime starts, so one binary runs every candidate on the same workload in the same session. The selector is experimental and internal in intent: `Candidate`, `Runtime::multi_thread_with`, `Runtime::current_thread_with` and the variable exist only with the `candidates` feature, and no application depends on them. The slot policy is a `#[doc(hidden)]` constructor of `turul-rt-executor`, which is not published.

When the comparison selects a default, the candidates that lose are deleted in that slice, with their callers, tests and the selector's variants; the selector then goes if one candidate remains.

## Proposals for the maintainer

Each is one decision, and none is built.

1. **A runtime builder.** `turul_rt_native::Runtime::builder().workers(n).thread_name(..).build()`, and the same on the tokio backend, replacing the constructors. Say yes to this if you want the worker count, thread names and (later) a cooperative budget to be set in one place. Without it, the two constructors keep working and nothing breaks.
2. **`#[turul_rt::main]`.** `#[turul_rt::main(runtime = turul_rt_native::Runtime, worker_threads = 4)]` on an `async fn main`, expanding to the builder and `block_on`, parameterised by the runtime type like `#[turul_rt::test]` (the macro crate names no backend). It would also install the runtime's handle as the process default, so that `RuntimeHandle::current()` works outside tasks. It depends on proposal 1 only for options beyond `worker_threads`. Without it a binary writes six lines.
3. **A public `Scheduling` choice.** Only when a second policy qualifies on evidence, as a field of the builder. Before that the choice stays the experimental `Candidate`.
4. **Both backends from one macro.** `#[turul_rt::main]` takes one runtime. An application that wants two builds the second by hand and passes its handle; no macro form for two is proposed, because it would have to say which is the default.

## Proposed ADR amendments

| ADR | Amendment |
| --- | --- |
| ADR-001 | Runtime foundation: a backend is chosen by dependency, never by default; backends are additive and independent; an experimental scheduler selector may exist behind one feature of a backend crate and is deleted when the default is selected. Dependency policy: `async-executor` is a dependency of the reference backend only. |
| ADR-002 | D1: two lent-executor hooks behind two features, `Lent` with the `scoped` promise, and the discard function. D2: a task of a scoped backend carries no handle and installs nothing per poll; the backend's threads make the runtime current once. D4: the handle state wraps either executor's task. Obligations of a scoped backend: every thread that polls the executor's tasks, including a thread that ticks it, has entered the runtime. |
| ADR-006 | The native backend runs several schedulers selectable when a runtime starts; the reference is the default and the others are experiments. |
| ADR-009 | The candidates, the matrix that selects among them and the rule that a default follows evidence. |
