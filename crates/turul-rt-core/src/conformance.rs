//! Executable runtime contract: the checks every backend must pass, and the workloads the benchmark harness times.
//!
//! Backends run the checks in their tests, and the harness times the workloads, so one definition serves both.
//! Each check asserts its own result: a failure is a contract violation, not a measurement.

use std::future::{Future, pending, poll_fn};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::task::Poll;
use std::time::Duration;

use crate::sync::mpsc;
use crate::{BoxFuture, CancellationToken, JoinError, JoinHandle, RuntimeHandle};

// ---- Workloads. Timed by the harness; each asserts that its values arrive intact.

/// Spawns `n` trivial tasks, then joins them in order.
pub async fn spawn_join(handle: &RuntimeHandle, n: usize) {
    let handles: Vec<_> = (0..n).map(|i| handle.spawn(async move { i })).collect();
    for (i, task) in handles.into_iter().enumerate() {
        assert_eq!(task.await.expect("task completes"), i);
    }
}

/// The caller and one echo task exchange `rounds` values over two capacity-1 channels.
pub async fn pingpong(handle: &RuntimeHandle, rounds: u64) {
    let (to_echo, from_caller) = mpsc::channel::<u64>(1);
    let (to_caller, from_echo) = mpsc::channel::<u64>(1);
    let echo = handle.spawn(async move {
        while let Some(value) = from_caller.recv().await {
            if to_caller.send(value).await.is_err() {
                break;
            }
        }
    });
    for i in 0..rounds {
        to_echo.send(i).await.expect("echo task is alive");
        assert_eq!(from_echo.recv().await, Some(i));
    }
    drop(to_echo);
    echo.await.expect("echo task completes");
}

/// One producer task sends `n` values over a channel of `capacity`; the caller receives them in order.
pub async fn mpsc_transfer(handle: &RuntimeHandle, n: u64, capacity: usize) {
    let (tx, rx) = mpsc::channel::<u64>(capacity);
    let producer = handle.spawn(async move {
        for i in 0..n {
            tx.send(i).await.expect("consumer is alive");
        }
    });
    let mut expected = 0;
    while let Some(value) = rx.recv().await {
        assert_eq!(value, expected);
        expected += 1;
    }
    assert_eq!(expected, n);
    producer.await.expect("producer completes");
}

/// Sleeps for `duration` and returns how much longer than requested the sleep took.
pub async fn sleep_lateness(handle: &RuntimeHandle, duration: Duration) -> Duration {
    let start = handle.now();
    handle.sleep_until(start + duration).await;
    let elapsed = handle.now() - start;
    assert!(
        elapsed >= duration,
        "sleep finished {:?} early",
        duration - elapsed
    );
    elapsed - duration
}

/// Parks one task on a token, cancels it after `park`, and returns the time from `cancel()` until the task has
/// finished.
pub async fn cancel_to_observe(handle: &RuntimeHandle, park: Duration) -> Duration {
    let token = CancellationToken::new();
    let observed = token.clone();
    let observer = handle.spawn(async move { observed.cancelled().await });
    sleep_lateness(handle, park).await;
    let start = handle.now();
    token.cancel();
    observer.await.expect("observer sees the cancel");
    handle.now() - start
}

// ---- Checks. Each asserts one part of the contract. `CHECKS` lists them.

/// Runs `check` and panics if it has not finished within `limit`, so a broken contract fails instead of hanging.
/// The limit is measured on `handle`'s own clock and timer.
pub async fn within<F: Future>(handle: &RuntimeHandle, limit: Duration, check: F) -> F::Output {
    let mut check = Box::pin(check);
    let mut deadline = handle.sleep_until(handle.now() + limit);
    poll_fn(|cx| {
        if let Poll::Ready(output) = check.as_mut().poll(cx) {
            return Poll::Ready(output);
        }
        assert!(
            Pin::new(&mut deadline).poll(cx).is_pending(),
            "check did not finish within {limit:?}"
        );
        Poll::Pending
    })
    .await
}

pub async fn check_spawn_join(handle: &RuntimeHandle) {
    spawn_join(handle, 1000).await;
}

pub async fn check_pingpong(handle: &RuntimeHandle) {
    pingpong(handle, 1000).await;
}

/// Panics unless `result` is `Err(JoinError::Cancelled)`.
fn assert_cancelled<T>(result: Result<T, JoinError>) {
    match result {
        Err(error) if error.is_cancelled() => {}
        Err(error) => panic!("expected the task to be cancelled, but it ended with: {error}"),
        Ok(_) => panic!("expected the task to be cancelled, but it returned its output"),
    }
}

/// Abort cancels a task that has not yet run and one that is parked, and awaiting either reports `Cancelled`.
/// Aborting a task that has already finished does nothing, and awaiting it returns its output.
pub async fn check_abort(handle: &RuntimeHandle) {
    let unstarted = handle.spawn(pending::<()>());
    unstarted.abort();
    assert_cancelled(unstarted.await);

    let parked = handle.spawn(pending::<()>());
    sleep_lateness(handle, Duration::from_millis(5)).await;
    parked.abort();
    assert_cancelled(parked.await);

    let finished = handle.spawn(async { 41u8 });
    while !finished.is_finished() {
        sleep_lateness(handle, Duration::from_millis(1)).await;
    }
    finished.abort();
    assert_eq!(
        finished.await.expect("a finished task keeps its output"),
        41
    );
}

/// An aborted task's future has been dropped, with the task's runtime handle current, by the time its handle reports
/// the cancellation.
pub async fn check_abort_drops_the_future_first(handle: &RuntimeHandle) {
    struct Guard(Arc<AtomicBool>);
    impl Drop for Guard {
        fn drop(&mut self) {
            self.0
                .store(RuntimeHandle::try_current().is_some(), Ordering::SeqCst);
        }
    }
    for _ in 0..50 {
        let dropped_with_handle = Arc::new(AtomicBool::new(false));
        let guard = Guard(Arc::clone(&dropped_with_handle));
        let task = handle.spawn(async move {
            let _guard = guard;
            pending::<()>().await;
        });
        task.abort();
        assert_cancelled(task.await);
        assert!(
            dropped_with_handle.load(Ordering::SeqCst),
            "the handle reported the cancellation before the future dropped, or dropped it without the task's handle"
        );
    }
}

/// A panic is caught and reported as `Panicked`, with the panic payload.
pub async fn check_panic(handle: &RuntimeHandle) {
    let task: JoinHandle<()> = handle.spawn(async { panic!("conformance: expected panic") });
    let error = task.await.expect_err("the task panicked");
    assert!(error.is_panic() && !error.is_cancelled());
    let payload = error.into_panic();
    assert_eq!(
        payload.downcast_ref::<&str>(),
        Some(&"conformance: expected panic")
    );

    // An output that nobody takes is destroyed by the runtime, which contains its destructor's panic too: detached,
    // and aborted while its last poll runs.
    drop(handle.spawn(async { PanicsOnDrop }));
    let own: Arc<Mutex<Option<JoinHandle<PanicsOnDrop>>>> = Arc::default();
    let (go, gate) = crate::sync::mpsc::channel::<()>(1);
    let task = handle.spawn({
        let own = Arc::clone(&own);
        async move {
            let _ = gate.recv().await;
            if let Some(handle) = own.lock().unwrap_or_else(PoisonError::into_inner).as_ref() {
                handle.abort();
            }
            PanicsOnDrop
        }
    });
    *own.lock().unwrap_or_else(PoisonError::into_inner) = Some(task);
    go.send(()).await.expect("the task waits");
    let task = own.lock().unwrap_or_else(PoisonError::into_inner).take();
    // A backend may cancel such a task or let it finish; an output that arrives is kept from its destructor.
    match task.expect("kept above").await {
        Ok(output) => std::mem::forget(output),
        Err(error) => assert!(error.is_cancelled()),
    }
    assert_eq!(handle.spawn(async { 1 }).await.ok(), Some(1));
}

struct PanicsOnDrop;

impl Drop for PanicsOnDrop {
    fn drop(&mut self) {
        panic!("conformance: expected panic in an output's destructor");
    }
}

/// Blocking jobs run off the workers, report what they did once started, and are refused as unsupported where there
/// is no thread for them.
pub async fn check_blocking(handle: &RuntimeHandle) {
    #[cfg(target_arch = "wasm32")]
    assert!(matches!(
        handle.spawn_blocking(|| ()),
        Err(crate::SpawnBlockingError::Unsupported)
    ));
    #[cfg(not(target_arch = "wasm32"))]
    {
        // The job waits for a task, so it must not be holding the thread that runs tasks.
        let (send, receive) = std::sync::mpsc::channel();
        let waiting = handle
            .spawn_blocking(move || receive.recv().map(|sent: u8| sent + 1))
            .expect("accepted");
        handle
            .spawn(async move { send.send(6).expect("the job waits") })
            .await
            .expect("completes");
        assert_eq!(waiting.await.expect("completes"), Ok(7));

        let own = handle
            .spawn_blocking(RuntimeHandle::current)
            .expect("accepted");
        assert_eq!(&own.await.expect("completes"), handle);

        let panicked: JoinHandle<()> = handle
            .spawn_blocking(|| panic!("conformance: expected panic"))
            .expect("accepted");
        assert!(panicked.await.expect_err("panicked").is_panic());

        let scope = handle.scope();
        let (started, has_started) = async_channel::bounded(1);
        let (release, released) = std::sync::mpsc::channel::<()>();
        let running = scope
            .spawn_blocking(move || {
                started.send_blocking(()).expect("awaited");
                released.recv().is_ok()
            })
            .expect("accepted");
        has_started.recv().await.expect("the job starts");
        running.abort();
        scope.cancel();
        release.send(()).expect("the job waits");
        assert!(running.await.expect("a started job ran to its end"));

        let late = scope
            .spawn_blocking(|| panic!("conformance: a cancelled scope ran a job"))
            .expect("accepted");
        assert_cancelled::<()>(late.await);
    }
}

/// A reserved place is held while its task runs, and is free by the time the task's handle reports its end: completed,
/// aborted, cancelled by its scope, or panicked where a panic is caught. The places are a scope's, so that the check
/// leaves the runtime's limit alone.
pub async fn check_reserved_places(handle: &RuntimeHandle) {
    let limit = handle.scope().max_reserved_tasks(1);
    let place = || limit.try_reserve().expect("the place is free");

    let held = place();
    assert!(limit.try_reserve().is_err(), "a second place was given");
    handle.spawn(held.hold(async {})).await.expect("completes");

    let aborted = handle.spawn(place().hold(pending::<()>()));
    sleep_lateness(handle, Duration::from_millis(5)).await;
    assert!(
        limit.try_reserve().is_err(),
        "a waiting task let go of its place"
    );
    aborted.abort();
    assert_cancelled(aborted.await);

    let owner = handle.scope();
    let owned = owner.spawn(place().hold(pending::<()>()));
    owner.cancel();
    assert_cancelled(owned.await);

    // A panic aborts on wasm32-unknown, so there is nothing to catch there.
    #[cfg(not(target_arch = "wasm32"))]
    {
        let panicked: JoinHandle<()> =
            handle.spawn(place().hold(async { panic!("conformance: expected panic") }));
        assert!(panicked.await.expect_err("panicked").is_panic());
    }

    drop(place());
}

/// A task sees the handle that spawned it, still after awaits that may move it to another worker, and a task it
/// spawns through `RuntimeHandle::current()` belongs to the same runtime.
pub async fn check_task_context(handle: &RuntimeHandle) {
    let spawner = handle.clone();
    let task = handle.spawn(async move {
        for _ in 0..5 {
            assert_eq!(RuntimeHandle::try_current().as_ref(), Some(&spawner));
            sleep_lateness(&spawner, Duration::from_millis(1)).await;
        }
        RuntimeHandle::current()
            .spawn(async { RuntimeHandle::current() })
            .await
    });
    let grandchild_handle = task
        .await
        .expect("task completes")
        .expect("child task completes");
    assert_eq!(&grandchild_handle, handle);
}

/// Dropping a handle detaches the task, which keeps running.
pub async fn check_detach(handle: &RuntimeHandle) {
    let ran = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&ran);
    drop(handle.spawn(async move { flag.store(true, Ordering::SeqCst) }));
    sleep_lateness(handle, Duration::from_millis(50)).await;
    assert!(ran.load(Ordering::SeqCst), "detached task did not run");
}

/// Dropping a scope cancels the tasks it owns.
pub async fn check_scope_cancels_on_drop(handle: &RuntimeHandle) {
    let scope = handle.scope();
    let task = scope.spawn(pending::<()>());
    drop(scope);
    assert_cancelled(task.await);
}

/// Cancelling a child scope leaves its parent running; cancelling a parent reaches its children and grandchildren.
pub async fn check_scope_nesting(handle: &RuntimeHandle) {
    let parent = handle.scope();
    let child = parent.child();
    let child_task = child.spawn(pending::<()>());
    let survivor_handle = handle.clone();
    let survivor = parent.spawn(async move {
        // Long enough that a cancel wrongly propagated from the child would be seen at a later poll.
        sleep_lateness(&survivor_handle, Duration::from_millis(5)).await;
        7u8
    });
    drop(child);
    assert_cancelled(child_task.await);
    assert_eq!(survivor.await.expect("the parent's task survives"), 7);

    let middle = parent.child();
    let grandchild = middle.child();
    let deep = grandchild.spawn(pending::<()>());
    let owned = parent.spawn(pending::<()>());
    parent.cancel();
    assert_cancelled(owned.await);
    assert_cancelled(deep.await);
}

/// Token semantics: child cancel stays below; parent cancel reaches down and wakes waiters; a cancelled token
/// resolves at once, as does a child created after cancellation.
pub async fn check_token(handle: &RuntimeHandle) {
    let token = CancellationToken::new();
    assert!(!token.is_cancelled());
    let child = token.child_token();
    let grandchild = child.child_token();
    let sibling = token.child_token();

    child.cancel();
    assert!(child.is_cancelled() && grandchild.is_cancelled());
    assert!(!token.is_cancelled() && !sibling.is_cancelled());

    let waiting = token.clone();
    let waiter = handle.spawn(async move { waiting.cancelled().await });
    token.cancel();
    waiter.await.expect("the waiter sees the cancel");
    assert!(sibling.is_cancelled());

    token.cancelled().await;
    token.child_token().cancelled().await;

    // A cancel reaches every level, including below intermediate tokens that were dropped.
    let root = CancellationToken::new();
    let deep = {
        let middle = root.child_token();
        middle.child_token().child_token()
    };
    let kept = root.child_token().child_token();
    root.cancel();
    assert!(deep.is_cancelled() && kept.is_cancelled());
}

/// Bounded mpsc: FIFO and completeness over many messages; back-pressure at capacity; closure once every sender has
/// dropped.
pub async fn check_mpsc(handle: &RuntimeHandle) {
    mpsc_transfer(handle, 10_000, 4).await;

    let (first, rx) = mpsc::channel::<u8>(2);
    let second = first.clone();
    drop(first);
    second
        .send(9)
        .await
        .expect("the channel stays open while a sender remains");
    assert_eq!(rx.recv().await, Some(9));
    drop(second);
    assert_eq!(rx.recv().await, None);

    let (tx, rx) = mpsc::channel::<u8>(1);
    tx.send(1).await.expect("receiver is alive");
    let second_sent = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&second_sent);
    let blocked = handle.spawn(async move {
        tx.send(2).await.expect("receiver is alive");
        flag.store(true, Ordering::SeqCst);
    });
    sleep_lateness(handle, Duration::from_millis(10)).await;
    assert!(
        !second_sent.load(Ordering::SeqCst),
        "send completed into a full channel"
    );
    assert_eq!(rx.recv().await, Some(1));
    blocked.await.expect("blocked sender completes");
    assert!(second_sent.load(Ordering::SeqCst));
    assert_eq!(rx.recv().await, Some(2));
    assert_eq!(rx.recv().await, None);
}

/// The monotonic clock advances across a sleep, and the wall clock reads after the Unix epoch.
pub async fn check_time(handle: &RuntimeHandle) {
    let pause = Duration::from_millis(2);
    let earlier = handle.now();
    sleep_lateness(handle, pause).await;
    assert!(
        handle.now() >= earlier + pause,
        "monotonic clock did not advance across a sleep"
    );
    assert!(
        handle
            .wall_now()
            .duration_since(crate::SystemTime::UNIX_EPOCH)
            .is_ok(),
        "wall clock reads before the Unix epoch"
    );
    let earlier = handle.now();
    handle.sleep(pause).await;
    assert!(handle.now() >= earlier + pause, "`sleep` ended early");
    assert!(
        handle
            .timeout(pause, handle.sleep(Duration::MAX))
            .await
            .is_err(),
        "a sleep without end completed"
    );
    let earlier = handle.now();
    handle.sleep(pause).await;
    assert!(handle.now() >= earlier + pause, "`sleep` ended early");
    assert!(
        handle
            .timeout(pause, handle.sleep(Duration::MAX))
            .await
            .is_err(),
        "a sleep without end completed"
    );
    // A limit too long to add to the clock is no limit.
    assert_eq!(
        handle.timeout(Duration::MAX, async { 1 }).await.ok(),
        Some(1)
    );
    let sleep = handle.sleep_until(handle.now() + pause);
    assert!(
        handle.timeout(Duration::MAX, sleep).await.is_ok(),
        "a wait under a limit without end did not finish"
    );
}

/// One conformance check: a name for reports and the check itself.
pub struct Check {
    pub name: &'static str,
    pub run: for<'a> fn(&'a RuntimeHandle) -> BoxFuture<'a, ()>,
}

macro_rules! checks {
    ($($check:ident),+ $(,)?) => {
        &[$(Check {
            name: stringify!($check),
            run: |handle| Box::pin($check(handle)),
        }),+]
    };
}

/// Every check. A backend's test suite runs these, so a new check reaches every backend at once.
pub const CHECKS: &[Check] = checks![
    check_spawn_join,
    check_pingpong,
    check_abort,
    check_abort_drops_the_future_first,
    check_panic,
    check_reserved_places,
    check_blocking,
    check_task_context,
    check_detach,
    check_scope_cancels_on_drop,
    check_scope_nesting,
    check_token,
    check_mpsc,
    check_time,
];

// ---- Stress. The same checks at a scale that runs in seconds; a soak run repeats them for as long as it likes.

/// Returns `Pending` once, waking itself, so the task goes to the back of its queue.
async fn yield_once() {
    let mut yielded = false;
    poll_fn(|cx| {
        if yielded {
            return Poll::Ready(());
        }
        yielded = true;
        cx.waker().wake_by_ref();
        Poll::Pending
    })
    .await;
}

/// Counts how many of its kind have been dropped.
struct DropCount(Arc<AtomicUsize>);

impl Drop for DropCount {
    fn drop(&mut self) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

/// Eight tasks each spawn 5,000 tasks that spawn one more; every one runs exactly once.
pub async fn stress_spawn_storm(handle: &RuntimeHandle) {
    const SPAWNERS: usize = 8;
    const PER: usize = 5_000;
    let ran = Arc::new(AtomicUsize::new(0));
    let spawners: Vec<_> = (0..SPAWNERS)
        .map(|_| {
            let (handle, ran) = (handle.clone(), Arc::clone(&ran));
            handle.clone().spawn(async move {
                let tasks: Vec<_> = (0..PER)
                    .map(|_| {
                        let (inner, ran) = (handle.clone(), Arc::clone(&ran));
                        handle.spawn(async move {
                            ran.fetch_add(1, Ordering::SeqCst);
                            inner
                                .spawn(async move { ran.fetch_add(1, Ordering::SeqCst) })
                                .await
                        })
                    })
                    .collect();
                for task in tasks {
                    task.await.expect("outer task").expect("inner task");
                }
            })
        })
        .collect();
    for spawner in spawners {
        spawner.await.expect("spawner finishes");
    }
    assert_eq!(ran.load(Ordering::SeqCst), SPAWNERS * PER * 2);
}

/// Many scopes, nested, are cancelled by several tasks at once while their tasks run and park; every task's future
/// drops exactly once and every handle reports cancelled.
pub async fn stress_cancellation_storm(handle: &RuntimeHandle) {
    const ROUNDS: usize = 20;
    const TASKS: usize = 500;
    for _ in 0..ROUNDS {
        let dropped = Arc::new(AtomicUsize::new(0));
        let root = handle.scope();
        // The middle scope stays bound: a scope cancels its children when it drops.
        let middle = root.child();
        let scopes = [root.child(), middle.child(), root.child()];
        let mut joins = Vec::new();
        for scope in &scopes {
            for index in 0..TASKS {
                let guard = DropCount(Arc::clone(&dropped));
                joins.push(scope.spawn(async move {
                    let _guard = guard;
                    if index % 2 == 0 {
                        pending::<()>().await;
                    } else {
                        loop {
                            yield_once().await;
                        }
                    }
                }));
            }
        }
        // With no threads the scope is not `Send`, and only tasks of the one thread share it.
        #[cfg_attr(target_arch = "wasm32", allow(clippy::arc_with_non_send_sync))]
        let root = Arc::new(root);
        let cancellers: Vec<_> = (0..4)
            .map(|_| {
                let root = Arc::clone(&root);
                handle.spawn(async move { root.cancel() })
            })
            .collect();
        for canceller in cancellers {
            canceller.await.expect("canceller finishes");
        }
        for join in joins {
            assert!(matches!(join.await, Err(JoinError::Cancelled)));
        }
        assert_eq!(dropped.load(Ordering::SeqCst), TASKS * scopes.len());
    }
}

/// Thousands of timers, half of them dropped before they fire: none fires early, and the rest all fire.
pub async fn stress_timer_churn(handle: &RuntimeHandle) {
    const TIMERS: usize = 10_000;
    let fired = Arc::new(AtomicUsize::new(0));
    let tasks: Vec<_> = (0..TIMERS)
        .map(|index| {
            let (inner, fired) = (handle.clone(), Arc::clone(&fired));
            handle.spawn(async move {
                let deadline = inner.now() + Duration::from_millis(1 + (index % 40) as u64);
                let mut sleep = inner.sleep_until(deadline);
                if index % 2 == 0 {
                    // Poll it once, then give it up.
                    poll_fn(|cx| {
                        let _ = Pin::new(&mut sleep).poll(cx);
                        Poll::Ready(())
                    })
                    .await;
                    drop(sleep);
                } else {
                    sleep.await;
                    assert!(inner.now() >= deadline, "a timer fired early");
                    fired.fetch_add(1, Ordering::SeqCst);
                }
            })
        })
        .collect();
    for task in tasks {
        task.await.expect("timer task finishes");
    }
    assert_eq!(fired.load(Ordering::SeqCst), TIMERS / 2);
}

/// The stress checks. A backend's stress suite runs these.
pub const STRESS: &[Check] = checks![
    stress_spawn_storm,
    stress_cancellation_storm,
    stress_timer_churn
];
