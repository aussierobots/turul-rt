# ADR traceability and test audit

Date: 2026-12-20, against revision `225ce09` plus the commits that follow it in `git log`; the matrix rows were brought up to date on 2026-12-21, and the statements found stale on 2026-12-25. Scope: ADR-001 (master), ADR-002 and ADR-003, read as the source of expected behaviour. ADR-006 is cited where it amends them. Each ADR's status is in its index, [`docs/adr/README.md`](../adr/README.md). Test counts were taken on 2026-12-25.

`turul-http` and `turul-sse` left this repository on 2026-12-21 for the `turul-http` repository, with their tests, the soak and concurrency harnesses and ADR-003. Where a row names one of those tests or crates, it records what was verified while they were here; the tests run there now.

## Method

Every requirement in the ADRs' decision, rule, table and Confirmation text is listed and traced to the tests that exercise it. A cited test that does not exist is a defect of the ADR. No assertion is weakened and no delay added to make a test pass.

Status words: **Verified** (a test fails if the behaviour breaks, on every backend that implements it), **Partial** (some of it is tested, or on one backend), **Unverified** (the ADR requires it, nothing checks it), **Deferred** (the ADR or the park defers it; nothing is claimed).

Backend columns: ✓ the test runs on that backend; `test backend` the test is backend-independent and runs on a hand-driven backend; `–` not applicable; `no` no test on that backend.

## Test inventory

| Suite | Tests | Backends |
| --- | --- | --- |
| `turul-rt-core` (handle 8, scope 9, mpsc 9, default handle 1, token 9 + 3 + 1, markers 3, task record 25, executor form 19, executor allocations 1, lib 1) | 89 | test backends (`Manual`, `Ticked`, `Idle`) |
| `turul-rt` facade (lib 25, test macro 10, prelude 1, compile-fail 1) | 37 | the facade over each backend feature |
| loom models (`loom_task`, `loom_cancellation`; the executor's `idle`, `model` and `watch`; native's `readiness` and `driving`) | core 9 + 5; executor 4 + 15 + 1; native 1 + 6 | model checker: wrapped form and token; the executor's own code (`async-task`'s atomics are opaque to loom) |
| property tests (`token_properties`, `token_differential`) | 1 + 1 | tokio differential |
| `turul_rt_core::conformance::CHECKS` (12) and `STRESS` (3) | run by `turul-rt-tokio/tests/{conformance,stress}.rs` and `turul-rt-native/tests/{conformance,stress}.rs`; `CHECKS` but for `check_panic` also by `crates/turul-rt/tests/wasm.rs` | tokio and native, each on both flavours; both WebAssembly targets |
| `turul-rt-native` (lib 33, tasks 22, sockets 19, runtime context 12, destruction 11, conformance 3, late reader 2, test attribute 2, allocations 1, stress 1) | 106 | native; `scripts/check-candidates.sh` repeats them on every candidate |
| `turul-rt-wasm` (`runtime.rs`), and the facade's `wasm.rs` | run by `scripts/check-wasm.sh` | WASI under Wasmtime; the browser in headless Chrome |
| `turul-rt-executor` (lib 8, `lifecycle.rs` 208 across the policies, `fairness.rs` 34, turns 4, `allocations.rs` 1) | 255 | the executor alone |
| `turul-rt-tokio/tests`, with `test-util` (sockets 19, destruction 10, virtual time 10, runtime API 9, workloads 5, conformance 3, join handle 1, token differential 1, spawn phases 1 (ignored), stress 1; `allocations.rs` has its own `main` and is not counted) | 60 | tokio |
| Miri: the socket-free `turul-rt-core` tests and the executor's lib, lifecycle and fairness tests (`scripts/check-miri.sh`) | see left | interpreter |

Counts come from `cargo test … -- --list`; re-derive them with the gate commands in `scripts/ci-gates.sh`.

## Part 1. Matrix

### ADR-001

| Ref | Expected behaviour | Tests | Native | Tokio | Status | Gap |
| --- | --- | --- | --- | --- | --- | --- |
| Driver 1a | No turul public interface exposes a tokio type | none by tool; read by hand | – | – | **Unverified** | No public-API report (`cargo public-api`, rustdoc JSON) is run, though the Confirmation table lists one |
| Driver 1b | Without `rt-tokio`, no tokio `rt`, `time`, `net`, `process`, `fs`, `io-util` | `scripts/check-tokio.sh` (with self-test: every target and feature, and a tree that cannot be read fails), `check-independence.sh` | ✓ | ✓ (only `turul-rt-tokio` enables more) | **Verified** |  |
| Driver 1c | tokio only through allowlisted crates, `sync` only; `turul-rt`, `turul-rt-native` have none | `cargo deny`, `check-tokio.sh`, `check-independence.sh` (dependency trees, source scan) | ✓ | ✓ | **Verified** | |
| Driver 2 | Speed on A2A and MCP workloads; control stays responsive under load | `benchmarks/runtime-contract` (spawn, wake, channel, timer, cancel, idle memory) | measured | measured | **Partial** | No A2A/MCP workload, no responsiveness-under-CPU-load gate; frameworks not ported |
| Driver 3 | wasm32 servers and clients | `scripts/check-wasm.sh`: the tests of `turul-rt-wasm` and of the facade under Wasmtime and in headless Chrome, and the examples built for both targets | – | – | **Partial** | No sockets there, and the panic check and the stress set of the conformance suite do not run there. HTTP is checked in `turul-http` (ADR-014 Confirmation) |
| Drivers 4, 5 | Stateless MCP; durable work survives its host | none | – | – | **Deferred** | durable execution has no crate (M5) |
| Driver 7 | User work cannot stall control work | `a_control_task_runs_while_every_other_worker_is_held` (native, with a `Control` worker); `stress_spawn_storm` shows no loss; no latency test | ✓ | no | **Partial** | Latency is measured, not tested (`benchmarks/runtime-contract/traces/`); Tokio has no `Control` workers |
| Driver 8 | Small stable public surface | none | – | – | **Unverified** | No `cargo-semver-checks` (Versioning rule 4) |
| Driver 9 | Mature components for parsing, TLS, crypto | `deny.toml`; review | – | – | **Verified** | The parsing that has its own code (SSE framing) is in the `turul-http` repository |
| Decision 11 | `MaybeSend`, `MaybeSync` on user traits | `markers.rs`, trybuild `ui.rs`, `turul-rt-fixtures` on both wasm32 targets | test backend | – | **Verified** | |
| Handles | Cheap clone; several handles coexist; each test owns its runtime | `handle_api::{clones_are_equal_and_separate_handles_are_not,…}`, tokio `runtime_api` | ✓ (`block_on_makes_the_runtime_current`) | ✓ | **Verified** | |
| Task context | `current()` is the running task's handle, on any worker; outside a task, the default | conformance `check_task_context`; `task_record::{a_task_sees_the_handle…,current_panics_with_no_task_and_no_default}`; `default_handle.rs` | ✓ | ✓ | **Verified** | |
| Process default | Set once; a builder that finds none sets it on the backend the application chose (ADR-013 D3) | `default_handle.rs` | – | – | Set once: **Verified**; builder selection: **Deferred** | Frameworks not ported |
| Task: drop handle | Detaches | `check_detach`; `task_record`, `executor_form`, native `tasks.rs` | ✓ | ✓ | **Verified** | |
| Task: abort | Future dropped by the owning worker; awaiting gives `Cancelled`; no-op on a finished task | `check_abort`, `check_abort_drops_the_future_first`; nine loom models; `tasks.rs` (concurrent aborts, abort racing completion); `executor_form` | ✓ | ✓ | **Verified** | The seven handle mutants cannot be repeated: they were hand edits (ADR-002 D4) |
| Task: panic | Caught as `Panicked`; `panic = "abort"` aborts | `check_panic`, `task_record` panic tests, `executor_form` | ✓ | ✓ | Caught: **Verified**; `panic = "abort"`: **Unverified** | A property of the compiler profile, untested |
| Task: `spawn_local`, `spawn_blocking`, `shutdown(grace)` | As the table | `spawn_blocking` and `shutdown_timeout`: D12; `spawn_local`: none | ✓ | ✓ | `spawn_blocking`: see D12; `spawn_local`: **Deferred** | ADR-002 D9. The grace is for blocking jobs: pending tasks are cancelled at once: tokio `a_task_pending_when_the_runtime_drops_is_cancelled`; native `shutdown_cancels_pending_tasks_and_refuses_new_ones_on_both_flavours`, `a_task_spawned_after_shutdown_is_cancelled`, `a_destructor_that_spawns_during_shutdown_does_not_deadlock` |
| Task: `spawn` may move between workers | Destructor runs on whichever worker drops it | native `runtime_context.rs` asserts migration with the runtime current on every candidate that migrates (`owned` asserts none); tokio: `check_task_context` on a multi-thread runtime, which asserts no move | ✓ | – | **Partial** | No assertion of a move on tokio |
| Scopes | A scope cancels everything it owns on close or drop; scopes nest | `scope.rs` (9), `check_scope_cancels_on_drop`, `check_scope_nesting`, `stress_cancellation_storm` | ✓ | ✓ | **Verified** | The storm's nested scope was cancelled before use until review found it |
| Lifetimes | Request scope ends on client disconnect or deadline and cancels request work only; service `shutdown(grace)` drains requests | traced in the `turul-http` repository | – | – | **Elsewhere** | Subscription and durable lifetimes: **Deferred** (frameworks, M5) |
| Stream close vs durable task | Closing a response stream never cancels an accepted durable task | traced in the `turul-http` repository | – | – | **Elsewhere** | The protocol-level case needs `turul-task` |
| Execution providers (sandboxed tools, accelerators, remote) | Architecture only (ADR-001) | none | – | – | **Deferred** | No API until a first implementation |
| Execution classes | `Control`, `User`, `Blocking`, `Cpu`, weighted | `core/src/class.rs`; native compute workers, control workers and lending | `turul-rt-native/src/tests.rs` (isolation, scope ownership, lending bound, refusals) | – | **Partial** | Weights, `Blocking` and inheritance settings not built (ADR-002 D9) |
| Time: clocks | Monotonic and wall through the handle; no direct `Instant::now` outside backends | `handle_api` clocks, `check_time`; `clippy.toml` (gate) | ✓ | ✓ | **Verified** | |
| Time rule 3 | After a gap all overdue timers fire once, in deadline order | tokio `timers_due_in_one_advance_fire_in_deadline_order` | no | ✓ (paused clock) | **Partial** | No gap test on native; `Interval` is not built |
| Time rule 4 | Signed or leased values re-validated after a gap | none | – | – | **Deferred** | Framework behaviour |
| Virtual time | Manual first; auto-advance later | tokio `virtual_time.rs` (10), `paused-clock-test` example | `Unsupported` by design (ADR-006) | ✓ | Manual on tokio: **Verified**; native and auto-advance: **Deferred** | ADR-008 |
| Sync: `mpsc` | Bounded back-pressure, close on last sender drop, FIFO | `mpsc.rs` (9), `check_mpsc` | ✓ | ✓ | **Verified** (bounded) | Unbounded `mpsc` not built |
| Sync: `oneshot`, locks, `Notify`, `watch`, `broadcast`, `local::*` | As the table | none | – | – | **Deferred** | ADR-007; not built |
| `CancellationToken` | Parent reaches children, never the reverse; eager; surviving descendants | five loom models, `token_properties`, `token_differential` (tokio token as oracle), `token_wakeups`, `token_api`, `check_token` | ✓ | ✓ | **Verified** | The differential test runs on tokio by construction |
| Own-primitive testing rule | Invariants, loom, property, cancellation, Miri, differential | token: all; `mpsc`: tests and conformance only | – | – | **Partial** | `mpsc` is a newtype over `async-channel`; no loom for it by design |
| Native: reference backend | `async-executor`, `async-io` timers and reactor | `turul-rt-native/tests` (conformance 3, tasks 22, allocations 1, stress 1, runtime context 12, sockets 19, destruction 11 with 1 ignored) | ✓ | – | **Verified**, but for the gap in the destruction row below | |
| Native: first-party candidates | `borrowed`, `worker-local`, each with stealable slots; `worker-local-handoff`, `worker-local-watched`, `worker-local-selective`, `owned`, `owned-lending`; and the seven reactor drivers (ADR-006 D8, ADR-009) | the same suites on each, by `scripts/check-candidates.sh`; `runtime_context.rs`; executor `lifecycle`, `fairness`, `allocations`; loom models; the HTTP, SSE and concurrency-harness tests in the `turul-http` repository | ✓ | – | **Verified** here | The development default is `worker-local-handoff`; no final default is selected (ADR-009 D10). `turul-http` 520c099 records its suites run on the eight candidates that then existed; `worker-local-watched` has not run them; `owned` and `owned-lending` are not in its HTTP load. Message cost and latency at offered load: `message-cost-and-load.md`. Soaks of a candidate: ADR-009 C8 |
| Native: next-task slot settings | A shared slot keeps a task out from behind a long poll while a worker sleeps; a private one does not, and is given up when its worker leaves its run loop or another run takes its thread (ADR-009 D13) | `turul-rt-executor/tests/fairness.rs`, `tests/lifecycle.rs`, loom models in `src/model.rs`, `turul-rt-native` option and runtime tests, facade setting tests; Tokio's behaviour in `turul-rt-tokio/tests/next_task.rs` | ✓ | – | **Verified** here | Experimental; in no profile |
| Sockets | The two backends' `net` behave alike | `turul-rt-core/tests/common/sockets.rs` on both backends and flavours: bytes both ways, more than the buffers, half-close, drop, abort, refused and busy ports, shared accept loops, IPv6 | ✓ | ✓ | **Verified** | Hosted CI runs it on Linux; no test of a peer that resets mid-transfer |
| Runtime dropped by its own task | No panic, no wait on its own thread, pending tasks cancelled with the runtime current (ADR-002 D1 rule 4) | `turul-rt-core/tests/common/destruction.rs` on both backends; tasks woken from outside meanwhile on tokio and every first-party candidate | ✓ | ✓ | **Partial** | The reference can leave a task unresolved when it is woken during the executor's drop (ADR-006 D6); an ignored test reproduces it, and `docs/upstream/async-executor-drop-race/` holds a standalone reproduction with a proposed fix (ADR-009 C9) |
| Native: name resolution | A thread per lookup, at most 64 at once (ADR-001, ADR-006) | `a_host_name_resolves_and_connects`, `no_more_lookups_run_at_once_than_there_are_places`, `a_lookup_given_up_holds_its_place_until_the_resolver_returns`, `a_waiter_that_gives_up_after_its_wake_passes_the_place_on`, `a_runtimes_lookups_are_limited_and_an_ip_literal_is_not_one`, `name_lookups_default_to_sixty_four_and_none_at_all_is_refused`, `a_lookup_over_those_that_may_wait_fails_at_once_and_a_freed_place_in_the_queue_is_taken`, `with_none_allowed_to_wait_a_free_place_is_still_taken` | ✓ | – | **Verified** | – |
| Native: default backend gate | Beats tokio by the stated margins | `benchmarks/runtime-contract` | measured | measured | **Partial** | The gate's p99, throughput, memory, 2× overload (10 min) and 24 h soak rows are not met by any measurement here: 30 minutes ran, overload never |
| Scheduler requirements 1–7 | M7 | none | – | – | **Deferred** | |
| Unsafe | Safe Rust only; exception by ADR | `check-lints.sh`, `audit-unsafe.sh`, the compiler (`forbid`) | ✓ | ✓ | **Verified** | Dependencies contain unsafe code; they are inventoried, not judged |
| Host capabilities, profiles, durable execution, Lambda, AWS | M4 to M6 | none | – | – | **Deferred** | |
| Dependency criteria 1–5 | API report; runtime-free; restricted; feature isolation; behaviour | see Drivers 1a to 1c | | | 2, 3: **Verified**; 1: **Unverified**; 4: traced with the crates that have the features, in `turul-http`; 5: **Deferred** | |
| Cross: shutdown order | Stop accepting, close request scopes, flush SSE, cancel after grace | traced in the `turul-http` repository | – | – | **Elsewhere** | |
| Cross: panics | Captured per task; a `Control` panic logged | capture as above | ✓ | ✓ | Capture: **Verified**; logging: **Deferred** | No log sink exists |
| Cross: memory bounds | What is admitted has a limit and a stated overflow; run queues have none (ADR-001, proposed) | bounded `mpsc` (`mpsc.rs`); the HTTP limits are traced in the `turul-http` repository | ✓ | ✓ | **Partial** | No limit on tasks |
| Cross: DNS | Never blocks a worker | native `a_host_name_resolves_and_connects` | ✓ | no | **Partial** | tokio resolves through its own blocking pool, untested here |
| Cross: tracing, metrics, signals | `spawn` instruments; `RuntimeMetrics`; signals in the host adapter | none | – | – | **Deferred** | `Interval`, tracing, `RuntimeMetrics` have no follow-on ADR (ADR-001, Open questions) |
| Cross: platforms, MSRV | macOS aarch64, Linux x86_64; MSRV 1.94 | gates on fig and in hosted CI on Ubuntu; `cargo +1.94 check --workspace --locked` | ✓ | ✓ | macOS, Linux x86_64, MSRV: **Verified**; Linux aarch64, Lambda: **Deferred** | |
| Confirmation: cross-host streaming | Chunk splitting, slow consumer, disconnect, mid-stream cancel, event size, duration cap | traced in the `turul-http` repository | – | – | **Elsewhere** | |
| Confirmation: backend conformance | Every backend passes what it can do | `CHECKS` on native and tokio, and but for `check_panic` on both WebAssembly targets | ✓ | ✓ | **Verified** | |
| Confirmation: durable, framework, host e2e, start-up, AWS | | none | – | – | **Deferred** | |
| Confirmation: evidence of an application campaign | A row says workload version, revisions, runtime settings and validation, or is historical and provisional; streamed requests are measured | `benchmarks/runtime-contract/test_score.py` (`Evidence`, `Historical`, `ThreeComparisonsOfACampaign`) | ✓ | ✓ | **Verified** for the scorer | No campaign with this evidence has run yet; what `validated` stands for is `turul-http`'s to test |
| Versioning rules | `Backend` gains methods with defaults; `cargo-semver-checks` | `Backend::executor` has a default body | – | – | Default bodies: **Verified** by build; semver-checks: **Unverified** | |

### ADR-002

| Ref | Expected behaviour | Tests | Native | Tokio | Status | Gap |
| --- | --- | --- | --- | --- | --- | --- |
| D1 | Two hooks (`executor`, `reference_executor`) and the wrapped form; the executor form spawns the `Body` on the lent executor; a first-party backend that stopped drops a new task through the discard function | native `tasks.rs`, `a_task_spawned_after_shutdown_is_cancelled`; `executor_form.rs` (scoped and per-task); `a_task_spawned_after_shutdown_drops_its_future_with_its_runtime_current`; wrapped form by conformance on tokio and `task_record` | ✓ | wrapped form ✓ | **Verified** | |
| D1 allocations | Executor form in [1.0, 1.1) blocks per spawn for both `scoped` values; wrapped form in [2.0, 2.1) | `turul-rt-core/tests/executor_allocations.rs`; `turul-rt-native/tests/allocations.rs` on every candidate; tokio `allocations.rs` | ✓ | ✓ (three per spawn, accepted) | **Verified** | Measured on an undriven current-thread runtime, so spawns under running workers are unmeasured |
| D1 rule 2 | A backend must be able to drop its executor with tasks pending, each future dropped with its runtime current, on whichever thread drops it | `executor_form::shutdown_cancels_pending_tasks_and_drops_their_futures`, `shutdown_drops_a_waiting_and_a_queued_future_with_their_runtime_current`; native `runtime_context.rs` (foreign-thread wake during shutdown, shutdown during a poll); native deadlock test | ✓ | – | **Verified** | The rule covers any backend that stores tasks (P6). The tests failed first with the discard function removed |
| D1 features | `executor` and `reference-executor` are off for tokio users and absent on wasm32 | wasm32 gates build without them; `check-independence.sh` trees of `turul-rt` and of the executor; clippy on each feature combination of `turul-rt` | ✓ | ✓ | **Verified** | |
| D2 | `Body`: handle installed on every poll, panic caught, future dropped with the handle installed, panic in a destructor discarded | `a_future_dropped_by_an_abort_sees_its_runtime_handle`, `shutdown_cancels_…`, `an_aborted_task_is_dropped_with_its_handle_current`, `a_task_dropped_by_its_backend_is_dropped_with_its_handle_current`, `a_destructor_that_panics_on_abort_does_not_escape_the_backend` | ✓ | ✓ | **Verified** | |
| D3 | `JoinHandle` table: await, abort, finished, racing, twice, drop, `is_finished`, panic, waker, auto traits | `task_record` (25), `tasks.rs` (22), `executor_form` (19), nine loom models (wrapped form), `markers.rs` | ✓ | ✓ (wrapped form) | **Verified** | The executor form has no loom model of `async-task`; the executor's own models cover its shutdown and wake races |
| D4 | The five states and their invariants | `tasks.rs`, `executor_form`; Miri on the single-threaded part | ✓ | – | **Partial** | The seven mutants are hand edits, not kept; concurrency of the states is checked by native tests only, not by Miri or loom |
| D5 | `JoinError`, `PanicPayload` | `task_record` (display, panic message, resume, `Send + Sync`) | test backend | test backend | **Verified** | |
| D6 | Token semantics | as ADR-001 | ✓ | ✓ | **Verified** | `token_api` covers deep and branching trees; `child_token` clears dropped children only when its list is full (ADR-002 D6) |
| D7 | `MaybeSend`, `MaybeSync`, `BoxFuture` | `markers.rs`, trybuild, wasm32 fixtures | – | – | **Verified** | |
| D8 | Conformance by capability: `CHECKS` (13) for every backend, `STRESS` (3) for native's schedulers | `conformance.rs` and `stress.rs` of the two native-target backends; `crates/turul-rt/tests/wasm.rs` | ✓ | ✓ | **Verified** | On WebAssembly `check_panic` cannot run and `STRESS` is not required |
| D9 | Classes, `spawn_local`, `spawn_blocking`, `capabilities`, `shutdown(grace)` staged | classes in part (`TaskClass`, scoped spawning, compute and `Control` workers, lending); `spawn_blocking` (D12); `shutdown_timeout` | `turul-rt-native/src/tests.rs` | – | **Partial** | The rest is stated as deferred in the ADR |
| D10 | Cooperative budget: deferred by decision | none | – | – | **Deferred** | A task that never yields starves its worker on every backend; no test shows it |
| D11 | Places for reserved work, per runtime and per scope; freed with the future that holds them; `spawn` uncounted | `turul-rt-core/tests/reservations.rs`, its loom model, `check_reserved_places` in `CHECKS`, and the facade's limit tests | ✓ | ✓ | **Verified** | |
| D12 | Blocking jobs off the workers, bounded and refused at once; a cancelled waiting job frees its place; a started one runs on; shutdown bounded by the grace | `turul-rt-core/tests/blocking.rs`, `tests/loom_blocking.rs`, the first of these also under Miri (with tests for a failed start beside another submission and for the bound on cancelled closures), `check_blocking` on every backend and WebAssembly, the facade's blocking tests. A thread failure is tested with a starter that reports one and keeps the work, not against Tokio or the system refusing a thread; the defaults are untested against a workload |
| Dependencies | `async-executor`, `async-task`, `concurrent-queue`, `parking_lot` gated by target and feature | `cargo deny`, gates | ✓ | ✓ | **Verified** | |
| Exit | All gates pass | `scripts/ci-gates.sh` | | | Hosted CI runs them | |

### ADR-003

The HTTP and streaming contract moved with its crates to the `turul-http` repository, and its rows are traced there.

### ADR-013

Added 2026-12-22 with the facade and core split. In the rows above, `turul-rt` before that split is now `turul-rt-core`. Tests are in `crates/turul-rt/src/tests.rs` unless named.

| Row | What it requires | Checked by | Status |
| --- | --- | --- | --- |
| C1 | No library or backend depends on the facade | `check-independence.sh` (the macro crate is not checked) | **Partial** |
| C2 | Tokio only through its backend | `check-tokio.sh`, `check-independence.sh` | **Verified** |
| C3 | Each feature set builds, lints and tests | `run-examples.sh`, six feature sets | **Verified** |
| C4 | A backend must be there and none stands in | `a_backend_must_be_there_and_none_stands_in_for_another`; no test that a named backend wins over `TURUL_BACKEND` | **Partial** |
| C5 | What is absent is refused by name | `what_is_asked_for_and_absent_is_refused_by_name`, `an_unnamed_runtime_is_native_or_nothing` | **Verified** |
| C6 | Backends together in one process | `runtimes_of_each_backend_run_in_one_process` | **Verified** |
| C7 | The preludes are the same under every feature set | `check-independence.sh`; `tests/prelude.rs` imports every name, compiled under each set | **Verified** |
| C8 | The macros, sockets on the current runtime only | three `the_attribute_*` tests, `sockets_are_made_on_the_current_runtime_and_nowhere_else`, `tests/ui/macro` | **Verified** |
| C9 | Examples name no backend | `check-independence.sh` | **Verified** |
| C10 | A socket stays on the runtime that made it | `sockets_stay_on_the_runtime_that_made_them` and the tokio backend's tests | **Verified** |
| C11 | `turul-http`'s libraries depend on core only | that repository's `check-independence.sh`, at `82fd78a` | **Verified** there |
| C12 | Safe Rust | `check-lints.sh` | **Verified** |
| C13 | A renamed dependency works | `run-examples.sh` (renamed crate), `the_attribute_follows_the_path_it_is_given` | **Verified** |
| C14 | An unnamed runtime is native or nothing | `an_unnamed_runtime_is_native_or_nothing` across the C3 sets | **Verified** |
| C15 | The workload guides' code and commands work as written | documentation tests of `example-workload-guides`, `run-examples.sh` | **Verified** |
| C16 | A runtime says what it runs with, after precedence | `crates/turul-rt/tests/settings.rs`; `a_runtime_shows_the_settings_in_force_not_those_asked_for` | **Verified** |
| D7 | A profile is a complete set of the native settings, and a test holds what each name stands for (ADR-009 D12) | `each_profile_holds_the_settings_listed_for_its_name`, `a_profile_fills_in_what_neither_code_nor_a_variable_says`, `a_profiles_bound_on_a_busy_look_is_passed_over_by_a_driver_that_takes_none`, in `turul-rt-native` | **Verified** |

## Part 2. What stays unverified or deferred

Unverified: public-API independence by tool; `cargo-semver-checks`; `panic = "abort"`; a task moving between workers on Tokio; a long-gap timer test on native.
Left with the HTTP crates and not traced again here (they are `turul-http`'s): accept-error retry; zero grace; the stale pooled connection retry; the head at its limit and `max_headers`; the undetected-disconnect cases; trailers across a connection; the pool tests on native.
Deferred by decision: class weights and inheritance settings, `spawn_local`, a grace for pending tasks at shutdown, `HostCapabilities`, the cooperative budget, the other sync primitives, `Interval`, HTTP/2, CORS, other hosts, durable execution, Lambda and AWS, frameworks.
Known and not addressed: `RuntimeHandle::timeout` fixes its deadline at its first poll; the runtime handle is installed outside `catch_unwind`, so a task dropped during thread-local destruction could panic in `Drop`; a `RuntimeHandle` that outlives its Tokio runtime panics on sleep.
