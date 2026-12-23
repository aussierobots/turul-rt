#!/usr/bin/env python3
"""Builds variants of the native contract harness, each differing from the borrowed design in one place, for `producer_scaling.py`
and `integration_check.py` to compare.

Usage: build_variants.py TREE OUT_DIR TARGET_DIR VARIANT...

TREE is a copy of the repository as it was while the first-party executor was a patch to the native backend, with the patch applied:
`git archive 20f71cf | tar -x -C TREE`, then `git apply benchmarks/executor/native-backend.patch` in TREE. The variants edit that tree's
sources and restore them in place, so it must not be the working tree; the current tree has the layers as candidates instead. Each variant is built with `cargo build --release -p turul-rt-contract-harness
--no-default-features --features native` into TARGET_DIR and copied to OUT_DIR/var-NAME. Run its series with `NAME=OUT_DIR/var-NAME:turul`
(the Turul layer on the executor) or `NAME=OUT_DIR/var-NAME:reclaimable-local` (the executor alone).

The Turul layer's steps. Each differs from the one before it in this list in one place, except that borrowed is the reference and
extra-dispatch is borrowed with eight more calls:
  slot-mutex       the backend hands out `Option<Arc<Executor>>` from a mutex: a lock and a clone of the `Arc` on every spawn
  shared-count     the same without the mutex: a clone of the `Arc` on every spawn
  borrowed         the executor lent by reference (the reference design; no edit)
  no-handle-count  borrowed, and a task's body does not clone the runtime handle
  no-install       and does not install the handle in the thread's context around each poll
  no-catch         and does not catch a panic around each poll
  extra-dispatch   borrowed, with eight more virtual calls to `Backend::executor` on every spawn
Executor changes (borrowed, with the executor changed):
  padded           the registry shards and the idle-worker state each own their cache lines
  batch-steal      a worker that steals takes the victim's oldest task and up to half of the rest, at most 32 more
  lifo             the task a running task spawned or woke last runs next on the same worker, from a cell no other worker can see, for at
                   most three tasks in a row
  lifo-visible     the task a running task spawned or woke, when the slot is empty, goes to a queue of one that any worker can steal from;
                   the worker takes from it before its own queue on three of every four turns
"""
import os
import shutil
import subprocess
import sys

TREE, OUT, TARGET = sys.argv[1:4]
NAMES = sys.argv[4:]

LIB = "benchmarks/executor/src/lib.rs"
IDLE = "benchmarks/executor/src/idle.rs"
HANDLE = "crates/turul-rt-core/src/handle.rs"
TASK = "crates/turul-rt-core/src/task.rs"
NATIVE = "crates/turul-rt-native/src/lib.rs"
FILES = [LIB, IDLE, HANDLE, TASK, NATIVE]

ARC_SIGNATURE = [
    ("    fn executor(&self) -> Option<&Executor> {\n        None\n    }", "    fn executor(&self) -> Option<Arc<Executor>> {\n        None\n    }"),
    ("            return task::spawn_on(executor, self, future);", "            return task::spawn_on(&executor, self, future);"),
]
NO_HANDLE_COUNT = ("            handle: Some(handle.clone()),", "            handle: { let _ = handle; None },")
NO_INSTALL = [
    ("        let previous = context::install(this.handle.take());\n        let polled = catch_unwind(AssertUnwindSafe(|| future.poll(cx)));\n        *this.handle = context::install(previous);\n",
     "        let polled = catch_unwind(AssertUnwindSafe(|| future.poll(cx)));\n"),
    ("    let previous = context::install(handle.take());\n    let _ = catch_unwind(AssertUnwindSafe(|| future.set(None)));\n    *handle = context::install(previous);\n",
     "    let _ = &handle;\n    let _ = catch_unwind(AssertUnwindSafe(|| future.set(None)));\n"),
]
NO_CATCH = [
    ("        let polled = catch_unwind(AssertUnwindSafe(|| future.poll(cx)));\n", "        let polled: std::thread::Result<Poll<Result<T, JoinError>>> = Ok(future.poll(cx));\n"),
    ("    let _ = catch_unwind(AssertUnwindSafe(|| future.set(None)));\n", "    future.set(None);\n"),
]

PADDED_TYPE = '''
/// Pads a value to its own pair of cache lines.
#[derive(Default)]
#[repr(align(128))]
pub(crate) struct Padded<T>(pub(crate) T);

impl<T> std::ops::Deref for Padded<T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.0
    }
}
'''

BATCH_STEAL = """                .find_map(|victim| {
                    let task = take(&self.locals[victim])?;
                    if let Some(own) = own {
                        let extra = (self.locals[victim].len() / 2).min(32);
                        for _ in 0..extra {
                            match self.locals[victim].pop() {
                                Ok(more) => {
                                    if let Err(error) = self.locals[own].push(more) {
                                        drop(error.into_inner());
                                        break;
                                    }
                                }
                                Err(_) => break,
                            }
                        }
                    }
                    Some(task)
                })"""

LOCAL_PUSH = """            Some(index) => match self.locals[index].push(runnable) {
                // A sleeping worker must be able to take the task while the owner runs a long poll. When no worker
                // sleeps this is one failed compare-and-swap.
                Ok(()) => self.wake_a_worker(),
                Err(PushError::Closed(runnable) | PushError::Full(runnable)) => drop(runnable),
            },"""

RUN_HEAD = """    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        let this = self.get_mut();
        let _home = HomeGuard::enter(this.core.id, this.index, &this.home);
        let mut ran = 0;
        loop {
            this.ticks = this.ticks.wrapping_add(1);
            match this.core.find(Some(this.index), this.ticks) {"""
RUN_TAIL = """                    if ran == TASKS_PER_TURN {
                        cx.waker().wake_by_ref();
                        return Poll::Pending;
                    }
                }
                Found::Closed => {
                    this.core.idle.wake_up(&mut this.sleeping);
                    return Poll::Ready(());
                }
                Found::Empty => {
                    // Sleep, then look at the queues again, so that a task queued in between is not missed.
                    if !this.core.idle.sleep(&mut this.sleeping, cx.waker()) {
                        return Poll::Pending;
                    }
                }
            }
        }
    }"""


def variants():
    return {
        "borrowed": [],
        "slot-mutex": [
            (HANDLE, ARC_SIGNATURE),
            (NATIVE, [
                ("struct NativeBackend(Arc<Executor>);", "struct NativeBackend(std::sync::Mutex<Option<Arc<Executor>>>);"),
                ("    fn executor(&self) -> Option<&Executor> {\n        Some(&self.0)\n    }", "    fn executor(&self) -> Option<Arc<Executor>> {\n        self.0.lock().unwrap().clone()\n    }"),
                ("RuntimeHandle::new(NativeBackend(Arc::clone(&executor)))", "RuntimeHandle::new(NativeBackend(std::sync::Mutex::new(Some(Arc::clone(&executor)))))"),
            ]),
        ],
        "shared-count": [
            (HANDLE, ARC_SIGNATURE),
            (NATIVE, [("    fn executor(&self) -> Option<&Executor> {\n        Some(&self.0)\n    }", "    fn executor(&self) -> Option<Arc<Executor>> {\n        Some(Arc::clone(&self.0))\n    }")]),
        ],
        "no-handle-count": [(TASK, [NO_HANDLE_COUNT])],
        "no-install": [(TASK, [NO_HANDLE_COUNT, *NO_INSTALL])],
        "no-catch": [(TASK, [NO_HANDLE_COUNT, *NO_INSTALL, *NO_CATCH])],
        "extra-dispatch": [(HANDLE, [(
            "        if let Some(executor) = self.backend.executor() {\n            return task::spawn_on(executor, self, future);",
            "        for _ in 0..8 {\n            std::hint::black_box(self.backend.executor().is_some());\n        }\n        if let Some(executor) = self.backend.executor() {\n            return task::spawn_on(executor, self, future);")])],
        "padded": [
            (LIB, [
                ("type Shard = Mutex<Entries>;\n\nfn lock(shard: &Shard) -> MutexGuard<'_, Entries> {\n    shard.lock().unwrap_or_else(PoisonError::into_inner)\n}",
                 "#[derive(Default)]\n#[repr(align(128))]\nstruct Shard(Mutex<Entries>);\n\nfn lock(shard: &Shard) -> MutexGuard<'_, Entries> {\n    shard.0.lock().unwrap_or_else(PoisonError::into_inner)\n}"),
                ("    next_home: AtomicUsize,\n}", "    next_home: idle::Padded<AtomicUsize>,\n}"),
                ("                next_home: AtomicUsize::new(0),", "                next_home: idle::Padded(AtomicUsize::new(0)),"),
            ]),
            (IDLE, [
                ("/// The sleeping workers and the flag that lets a queued task skip the lock.", PADDED_TYPE + "\n/// The sleeping workers and the flag that lets a queued task skip the lock."),
                ("    sleepers: Mutex<Sleepers>,", "    sleepers: Padded<Mutex<Sleepers>>,"),
                ("    woken: AtomicBool,\n}", "    woken: Padded<AtomicBool>,\n}"),
                ("        lock(&self.sleepers)", "        lock(&self.sleepers.0)"),
            ]),
        ],
        "batch-steal": [(LIB, [("                .find_map(|victim| take(&self.locals[victim]))", BATCH_STEAL)])],
        "lifo": [(LIB, [
            ("    static WORKER: Cell<Option<(usize, usize)>> = const { Cell::new(None) };",
             "    static WORKER: Cell<Option<(usize, usize)>> = const { Cell::new(None) };\n    /// The task a running task woke or spawned last, which the worker runs next.\n    static LIFO: Cell<Option<Runnable>> = const { Cell::new(None) };"),
            (LOCAL_PUSH, """            Some(index) => {
                if let Some(previous) = LIFO.replace(Some(runnable)) {
                    match self.locals[index].push(previous) {
                        Ok(()) => self.wake_a_worker(),
                        Err(PushError::Closed(runnable) | PushError::Full(runnable)) => drop(runnable),
                    }
                }
            }"""),
            (RUN_HEAD, """    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        let this = self.get_mut();
        let _home = HomeGuard::enter(this.core.id, this.index, &this.home);
        let mut ran = 0;
        let mut lifo_run = 0;
        let result = loop {
            this.ticks = this.ticks.wrapping_add(1);
            let found = match LIFO.take() {
                Some(runnable) if lifo_run < 3 => {
                    lifo_run += 1;
                    Found::Task(runnable)
                }
                other => {
                    lifo_run = 0;
                    if let Some(runnable) = other {
                        let _ = this.core.locals[this.index].push(runnable);
                    }
                    this.core.find(Some(this.index), this.ticks)
                }
            };
            match found {"""),
            (RUN_TAIL, """                    if ran == TASKS_PER_TURN {
                        cx.waker().wake_by_ref();
                        break Poll::Pending;
                    }
                }
                Found::Closed => {
                    this.core.idle.wake_up(&mut this.sleeping);
                    break Poll::Ready(());
                }
                Found::Empty => {
                    // Sleep, then look at the queues again, so that a task queued in between is not missed.
                    if !this.core.idle.sleep(&mut this.sleeping, cx.waker()) {
                        break Poll::Pending;
                    }
                }
            }
        };
        if let Some(runnable) = LIFO.take() {
            let _ = this.core.locals[this.index].push(runnable);
            this.core.wake_a_worker();
        }
        result
    }"""),
        ])],
        "lifo-visible": [(LIB, [
            ("    locals: Vec<ConcurrentQueue<Runnable>>,\n    idle: Idle,",
             "    locals: Vec<ConcurrentQueue<Runnable>>,\n    /// A queue of one for each worker: the task a running task woke or spawned, which the worker runs next and any worker can take.\n    slots: Vec<ConcurrentQueue<Runnable>>,\n    idle: Idle,"),
            (LOCAL_PUSH, """            Some(index) => match self.slots[index].push(runnable) {
                Ok(()) => self.wake_a_worker(),
                Err(PushError::Closed(runnable)) => drop(runnable),
                Err(PushError::Full(runnable)) => match self.locals[index].push(runnable) {
                    Ok(()) => self.wake_a_worker(),
                    Err(PushError::Closed(runnable) | PushError::Full(runnable)) => drop(runnable),
                },
            },"""),
            ("""            own.and_then(|own| take(&self.locals[own]))
                .or_else(|| take(&self.queue))""", """            own.and_then(|own| {
                if tick % 4 != 0 {
                    take(&self.slots[own]).or_else(|| take(&self.locals[own]))
                } else {
                    take(&self.locals[own]).or_else(|| take(&self.slots[own]))
                }
            })
            .or_else(|| take(&self.queue))"""),
            ("take(&self.queue).or_else(|| take(&self.locals[own.unwrap_or(0)]))",
             "take(&self.queue).or_else(|| take(&self.locals[own.unwrap_or(0)])).or_else(|| take(&self.slots[own.unwrap_or(0)]))"),
            ("                .find_map(|victim| take(&self.locals[victim]))",
             "                .find_map(|victim| take(&self.locals[victim]).or_else(|| take(&self.slots[victim])))"),
            ("""                locals: if local_queues {
                    (0..shards).map(|_| ConcurrentQueue::unbounded()).collect()
                } else {
                    Vec::new()
                },""", """                locals: if local_queues {
                    (0..shards).map(|_| ConcurrentQueue::unbounded()).collect()
                } else {
                    Vec::new()
                },
                slots: if local_queues {
                    (0..shards).map(|_| ConcurrentQueue::bounded(1)).collect()
                } else {
                    Vec::new()
                },"""),
            ("        for local in &self.locals {\n            local.close();\n        }", "        for local in self.locals.iter().chain(&self.slots) {\n            local.close();\n        }"),
            ("        for local in &self.locals {\n            while let Ok(runnable) = local.pop() {\n                drop(runnable);\n            }\n        }",
             "        for local in self.locals.iter().chain(&self.slots) {\n            while let Ok(runnable) = local.pop() {\n                drop(runnable);\n            }\n        }"),
        ])],
    }


def build(name, edits):
    saved = {path: open(f"{TREE}/{path}").read() for path in FILES}
    try:
        for path, pairs in edits:
            text = open(f"{TREE}/{path}").read()
            for old, new in pairs:
                if text.count(old) != 1:
                    sys.exit(f"{name}: {path}: expected one match for {old[:70]!r}, found {text.count(old)}")
                text = text.replace(old, new)
            open(f"{TREE}/{path}", "w").write(text)
        env = {**os.environ, "CARGO_TARGET_DIR": TARGET}
        done = subprocess.run(["cargo", "build", "--release", "-p", "turul-rt-contract-harness", "--no-default-features", "--features", "native"],
                              cwd=TREE, env=env, capture_output=True, text=True)
        if done.returncode:
            sys.exit(f"{name} did not build:\n{done.stderr[-3000:]}")
        os.makedirs(OUT, exist_ok=True)
        shutil.copy(f"{TARGET}/release/turul-rt-contract-harness", f"{OUT}/var-{name}")
        print("built", name, flush=True)
    finally:
        for path, text in saved.items():
            open(f"{TREE}/{path}", "w").write(text)


if __name__ == "__main__":
    table = variants()
    for name in NAMES:
        if name not in table:
            sys.exit(f"unknown variant {name}; known: {' '.join(table)}")
        build(name, table[name])
