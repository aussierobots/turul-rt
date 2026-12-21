# A reclaimable executor for the native backend

Status: the crate `crates/turul-rt-executor`, which the native backend offers as candidates behind its `candidates` feature (ADR-006 D8). The
reference on `async-executor` stays the default until a comparison selects another (ADR-009; see "What needs a decision"). The measurements are in [`performance-investigation.md`](performance-investigation.md).

## Why

The native backend runs on `async-executor`. Its ordinary executor keeps every live task in one mutex-guarded registry, takes
that lock on every spawn and every completion, and holds it across the push to the run queue and the wake-up of a sleeping
worker. The investigation priced each piece: the lock held across the spawn is almost all of the cost, shared reference counts
are a small part, and where a task's entry goes in a sharded registry matters (an entry kept by the spawning thread brings the
single lock back when one worker spawns many tasks).

`async-executor`'s static executor has no registry, and so can neither shut down nor drop a waiting task: `Executor::leak`
turns an executor into a reference that lasts for the life of the process. That is why the prototype is not the static executor
with a registry bolted on. A leaked executor per runtime leaks the executor's state, every task still in its queue and every
waiting task's future each time a runtime is dropped.

## What it must satisfy

| # | Requirement | Source |
| --- | --- | --- |
| R1 | When the last handle to the executor drops, every task it holds is cancelled and its future dropped, with the runtime handle current | ADR-002 D4 |
| R2 | A task never polled, a task waiting, a task whose waker is held elsewhere (a timer, a channel) and a detached task are all dropped at shutdown | ADR-002 D2 |
| R3 | Aborting a task drops its future on a worker, never on the caller, and the task leaves the registry when its future drops | ADR-002 D3 |
| R4 | The last handle can drop inside a task's own drop, on a worker, without deadlock | ADR-002 D4, point 2 |
| R5 | After shutdown a spawn returns a cancelled task and runs nothing | ADR-002 D4 |
| R6 | One allocation per spawn | ADR-002 D4 |
| R7 | Safe Rust; Miri clean (which also fails a leak, and so a reference cycle) | CLAUDE.md |
| R8 | The state is freed once the executor, its workers and every task are gone: no cycle outlives shutdown | this document |

## Design

- **Queue.** One shared `ConcurrentQueue<Runnable>`. A task is spawned with `async_task::Builder::spawn`, so the task, its
  schedule function and its future are one allocation, and the handle is the `async_task::Task` that the contract's
  executor-form handle already wraps. The schedule function holds the executor's shared state.
- **Registry.** One shard (a mutex around a list of wakers and a free list) for each worker. A task lists its waker in the shard
  of the worker that first polls it, and removes it when its future drops (a drop guard around the future). A worker that runs
  its tasks to the end locks only its own shard. A task not yet polled is not listed: it is in the queue.
- **Shutdown.** Close the queue. Close each shard (it then refuses entries), take its wakers out under the lock, and wake them
  with no lock held: a woken task on a closed queue is dropped, which drops its future, which takes its shard's lock to leave
  the list. Then drain the queue. A task first polled during shutdown finds its shard closed, wakes itself, and is dropped by
  that wake. Shutdown is idempotent, and safe to call again from inside a task.
- **Reclamation.** The state is shared by the executor, each worker's `run` future and each task's schedule function. Shutdown
  empties the registry, which breaks the only cycle (state, registry, waker, task, schedule function, state). The state is freed
  with the last of them. A waker kept elsewhere holds its task's memory until it is dropped or woken, and nothing else.
- **Idle workers.** The protocol of `async-executor`'s ticker, written afresh: a list of sleeping workers under one mutex, and an
  atomic flag that says a worker has been woken and has not yet looked for work, so a queued task costs no lock when nobody
  sleeps or one is already on its way. A first version that used `event-listener` for this took the listener list's lock on every
  idle transition and was several times slower on tasks that wake each other at eight and twelve workers; the investigation
  records it. The protocol is its own module (`src/idle.rs`) over a synchronisation shim (`src/sync.rs`), so that the loom model
  compiles the same code. A queued task and a worker that is going to sleep each write one flag and read the other's, with a full
  fence between (the classic store-then-load pairing), so one of them always sees the other.
- **Local queues (optional).** `Executor::with_local_queues` gives each worker a queue. A task that a worker spawns or wakes goes
  there, the worker takes it next, and an idle worker steals from it; tasks from other threads go to the shared queue. The shared
  queue is looked at first every 61 ticks. Every local push wakes a sleeping worker, if one sleeps (one failed compare-and-swap
  when none does): a first version woke one only when the queue held a second task, and a task queued behind a long poll then
  waited for it while other workers slept (`tests/fairness.rs`). A caller of `try_tick` is not a worker: what it spawns goes to
  the shared queue.
- **I/O.** A worker is a future, `Executor::run`, that a caller drives with `async_io::block_on`, so a worker with nothing to do
  waits in the reactor as the native backend's workers do today.

## How each requirement is checked

`crates/turul-rt-executor/tests/lifecycle.rs` runs every test on the shared queue, with local queues and with stealable slots (16 tests each).
`tests/fairness.rs` checks that work queued behind a long poll reaches an idle worker, and the unit tests check what a tick spawns and
that nothing runs once the queue has closed. Each property below was also broken on purpose in the source, and a test failed each
time:

| Requirement | Test | Defect that it catches |
| --- | --- | --- |
| R1, R2 never polled | `a_task_that_was_never_polled_is_dropped_at_shutdown` | queue not drained |
| R1, R2 waiting, detached | `a_waiting_task_is_dropped_at_shutdown`, `a_detached_task_is_dropped_at_shutdown` | wakers dropped and not woken |
| R2 waker kept elsewhere | `a_waker_kept_elsewhere_does_not_hold_the_executor_or_the_future_after_shutdown` | wakers dropped and not woken |
| R3 | `a_cancelled_task_is_dropped_by_the_next_tick_and_leaves_the_registry` | entry not removed on drop |
| R4 | `the_last_handle_can_drop_inside_a_task_that_shutdown_drops` | a shard lock held across the wake (the test hangs) |
| R5 | `spawning_after_shutdown_drops_the_task_at_once` | |
| First poll after shutdown | `a_task_polled_for_the_first_time_after_shutdown_is_dropped` (unit test, deterministic), `a_task_that_first_polls_during_shutdown_is_dropped` | a shard that does not close, or accepts an entry once closed |
| R6 | `tests/allocations.rs`: blocks per spawn, and per run and join, counted with `dhat` | |
| R8 | `the_state_is_freed_when_the_executor_and_every_task_are_gone`, and the weak reference checks in the thread tests | |
| Races | `shutdown_races_with_spawning_cancelling_and_waking`: three spawners, three workers, wakers handed out and woken after shutdown, 30 rounds; every future dropped exactly once and the state freed | |

## Connected to the native backend (candidates)

The native backend's `candidates` feature runs this executor in four forms beside the reference (`turul-rt-native`, `Candidate`): `borrowed`
(`Backend::executor` lends `Lent { executor, scoped: false }`, a borrow: no mutex and no shared count on a spawn, and each task holds a
handle), `worker-local` (`scoped: true`: each worker makes the runtime current once and a task holds nothing), and each of those with a slot
for one task per worker that any worker may take (`Executor::with_stealable_slots`). Workers drive `Executor::run`, the current-thread form
joins it with the future, and shutdown stops and joins the workers and then calls `Executor::shutdown`. `RuntimeHandle::new` registers the
executor's discard function, so a future dropped on a foreign thread during shutdown sees its own runtime. The native, HTTP, SSE and stress
suites pass on every candidate (`scripts/check-candidates.sh`).

`benchmarks/runtime-contract/run_candidates.sh` measures every candidate in one session (`candidate-*.tsv`, [`candidate-matrix.md`](candidate-matrix.md)).
An earlier study of the borrowed design from a patched tree is `integration-check.tsv`, and `producer-scaling.tsv` measures one to
eight producers, including the first connection, where every spawn took a mutex to reach the executor, and variants that remove the
mutex, the shared count, the handle clone, the per-poll install and the panic catch one at a time. The
tables, the burst-size sweep, the padding, batched-stealing and last-in-first-out variants and the event-stream study are in
`performance-investigation.md` ("The Turul layer on the first-party executor, and what else was tried") and the conclusions for the
abstraction in `runtime-abstraction-review.md`. The reference is still the default.

## What is not verified

- The idle-worker protocol (`src/idle.rs`) has a loom model built from the module's own code, with the standard types swapped for
  loom's (`src/sync.rs`) and the task queue's loom form standing in for the executor's queue: two workers and two queued tasks, and
  a worker that is woken for a task and goes away. It passes at three pre-emptions (about a minute and a half) and fails when the
  fence in `wake_one` is removed and when `leave` stops handing the wake-up on. The model could not show that the fence in `sleep`
  is needed: loom does not move a load ahead of an earlier store, so removing it changes nothing there. The pairing needs it on
  weaker hardware, so it stays. `async-task` itself is not loom-modelled; the queue and the tasks are stand-ins.
- Miri runs the library, lifecycle and fairness tests (`scripts/check-miri.sh`; about ten minutes), and three of the thread tests skip themselves there.
- Linux. macOS only.
- Fairness under sustained overload, and the shared-queue check interval of 61, are unexamined.
- The HTTP and event-stream studies have not been run on it; only the conformance, stress and allocation suites of `turul-rt-native` have (see below).

## What needs a decision

`Backend::executor` lends `Arc<async_executor::Executor<'static>>` (ADR-002 D4). Using this executor in the native backend means
a first-party executor type in that signature (or a trait over it), which changes a public contract that is still Proposed. The
options:

1. **Keep `async_executor::Executor`.** No contract change; the registry lock stays. Native keeps its measured spawn cost.
2. **A first-party `Executor` in `turul-rt`** behind the `executor` feature, with the spawn, run and shutdown surface above. The
   executor-form handle is unchanged, because the task handle is still `async_task`'s. Needs ADR-002 to be amended before it is
   accepted, and the verification above.
3. **A trait** that both executors implement, so that the contract does not name a type. More indirection on the spawn path, which
   is what the executor form exists to avoid.

Recommendation: option 2, after the Turul layer's cost is split (it is the largest piece left at two of the three spawn sites).
No production change before you say so.
