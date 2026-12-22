//! Spawn, abort, join and shutdown on a backend whose executor allocates the task record.

use std::future::{Future, pending};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Wake, Waker};
use std::thread;

use turul_rt_core::{Duration, JoinError, JoinHandle, RuntimeHandle};
use turul_rt_native::Runtime;

/// Counts its own drops, and notes whether a runtime handle was current while it dropped.
#[derive(Clone)]
struct DropWatch {
    drops: Arc<AtomicUsize>,
    saw_handle: Arc<AtomicBool>,
}

impl Default for DropWatch {
    fn default() -> Self {
        Self {
            drops: Arc::default(),
            // Every drop must see a handle, so this starts true and each drop can only clear it.
            saw_handle: Arc::new(AtomicBool::new(true)),
        }
    }
}

struct Guard(DropWatch);

impl DropWatch {
    fn guard(&self) -> Guard {
        Guard(self.clone())
    }

    fn drops(&self) -> usize {
        self.drops.load(Ordering::SeqCst)
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        self.0
            .saw_handle
            .fetch_and(RuntimeHandle::try_current().is_some(), Ordering::SeqCst);
        self.0.drops.fetch_add(1, Ordering::SeqCst);
    }
}

#[derive(Default)]
struct Wakes(AtomicUsize);

impl Wake for Wakes {
    fn wake(self: Arc<Self>) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

impl Wakes {
    fn count(&self) -> usize {
        self.0.load(Ordering::SeqCst)
    }
}

fn pending_task(handle: &RuntimeHandle, guard: Guard) -> JoinHandle<()> {
    handle.spawn(async move {
        let _guard = guard;
        pending::<()>().await;
    })
}

fn assert_cancelled<T>(result: Result<T, JoinError>) {
    match result {
        Err(error) if error.is_cancelled() => {}
        Err(error) => panic!("expected the task to be cancelled, but it ended with: {error}"),
        Ok(_) => panic!("expected the task to be cancelled, but it returned its output"),
    }
}

fn settle(runtime: &Runtime, duration: Duration) {
    let handle = runtime.handle();
    runtime.block_on(handle.sleep_until(handle.now() + duration));
}

#[test]
fn aborting_wakes_whoever_awaits_the_handle_at_once() {
    let runtime = Runtime::multi_thread(2).unwrap();
    let mut victim = pending_task(&runtime.handle(), DropWatch::default().guard());
    let wakes = Arc::new(Wakes::default());
    let waker = Waker::from(Arc::clone(&wakes));
    let mut cx = Context::from_waker(&waker);
    assert!(Pin::new(&mut victim).poll(&mut cx).is_pending());

    victim.abort();

    assert!(
        wakes.count() >= 1,
        "the abort did not wake the waker the handle was polled with"
    );
    assert_cancelled(runtime.block_on(victim));
}

#[test]
fn a_future_is_dropped_before_its_aborted_handle_resolves() {
    let runtime = Runtime::multi_thread(2).unwrap();
    let handle = runtime.handle();
    // Aborts race the first poll: some tasks have started and some have not.
    for round in 0..200 {
        let watch = DropWatch::default();
        let task = pending_task(&handle, watch.guard());
        if round % 2 == 0 {
            settle(&runtime, Duration::from_millis(1));
        }
        task.abort();
        assert_cancelled(runtime.block_on(task));
        assert_eq!(
            watch.drops(),
            1,
            "round {round}: the future outlived its handle's result"
        );
    }
}

#[test]
fn an_aborted_task_is_finished_once_its_future_is_dropped() {
    let runtime = Runtime::multi_thread(2).unwrap();
    let watch = DropWatch::default();
    let task = pending_task(&runtime.handle(), watch.guard());
    task.abort();
    while !task.is_finished() {
        settle(&runtime, Duration::from_millis(1));
    }
    assert_eq!(
        watch.drops(),
        1,
        "the task reported finished while its future was alive"
    );
    assert_cancelled(runtime.block_on(task));
}

#[test]
fn aborting_twice_is_the_same_as_aborting_once() {
    let runtime = Runtime::multi_thread(2).unwrap();
    let task = pending_task(&runtime.handle(), DropWatch::default().guard());
    task.abort();
    task.abort();
    assert_cancelled(runtime.block_on(task));
}

#[test]
fn an_abort_after_the_task_finished_keeps_its_output() {
    let runtime = Runtime::multi_thread(2).unwrap();
    let task = runtime.handle().spawn(async { 41u8 });
    while !task.is_finished() {
        settle(&runtime, Duration::from_millis(1));
    }
    task.abort();
    assert!(task.is_finished());
    assert_eq!(
        runtime
            .block_on(task)
            .expect("a finished task keeps its output"),
        41
    );
}

#[test]
fn an_abort_racing_completion_gives_the_output_or_cancelled_and_never_hangs() {
    let runtime = Runtime::multi_thread(4).unwrap();
    let handle = runtime.handle();
    for _ in 0..2000 {
        let task = handle.spawn(async { 7u8 });
        let finished_before = task.is_finished();
        task.abort();
        match runtime.block_on(task) {
            Ok(output) => assert_eq!(output, 7),
            Err(error) => {
                assert!(error.is_cancelled());
                assert!(
                    !finished_before,
                    "an abort discarded the output of a finished task"
                );
            }
        }
    }
}

#[test]
fn aborts_and_finished_checks_from_many_threads_agree() {
    let runtime = Runtime::multi_thread(2).unwrap();
    let watch = DropWatch::default();
    let task = pending_task(&runtime.handle(), watch.guard());
    thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                for _ in 0..1000 {
                    task.abort();
                    task.is_finished();
                }
            });
        }
    });
    assert_cancelled(runtime.block_on(task));
    assert_eq!(watch.drops(), 1);
}

#[test]
fn a_handle_polled_with_a_new_waker_wakes_the_new_one() {
    let runtime = Runtime::multi_thread(2).unwrap();
    let (open, gate) = async_channel::bounded::<()>(1);
    let mut task = runtime.handle().spawn(async move {
        let _ = gate.recv().await;
    });
    let first = Arc::new(Wakes::default());
    let second = Arc::new(Wakes::default());
    let first_waker = Waker::from(Arc::clone(&first));
    let second_waker = Waker::from(Arc::clone(&second));
    assert!(
        Pin::new(&mut task)
            .poll(&mut Context::from_waker(&first_waker))
            .is_pending()
    );
    assert!(
        Pin::new(&mut task)
            .poll(&mut Context::from_waker(&second_waker))
            .is_pending()
    );

    open.try_send(()).unwrap();
    while second.count() == 0 {
        settle(&runtime, Duration::from_millis(1));
    }
    assert!(matches!(
        Pin::new(&mut task).poll(&mut Context::from_waker(&second_waker)),
        Poll::Ready(Ok(()))
    ));
}

#[test]
fn a_handle_that_was_aborted_after_a_poll_wakes_the_waker_of_its_latest_poll() {
    let runtime = Runtime::multi_thread(2).unwrap();
    let mut task = pending_task(&runtime.handle(), DropWatch::default().guard());
    let first = Arc::new(Wakes::default());
    let second = Arc::new(Wakes::default());
    let first_waker = Waker::from(Arc::clone(&first));
    let second_waker = Waker::from(Arc::clone(&second));
    assert!(
        Pin::new(&mut task)
            .poll(&mut Context::from_waker(&first_waker))
            .is_pending()
    );
    assert!(
        Pin::new(&mut task)
            .poll(&mut Context::from_waker(&second_waker))
            .is_pending()
    );

    task.abort();
    assert!(second.count() >= 1, "the latest waker was not woken");
    // Cancelling a task that is waiting on its future's drop leaves the handle pending until the drop, which wakes
    // the waker of the handle's next poll.
    while Pin::new(&mut task)
        .poll(&mut Context::from_waker(&second_waker))
        .is_pending()
    {
        settle(&runtime, Duration::from_millis(1));
    }
}

#[test]
fn checking_whether_a_cancelling_task_finished_does_not_unregister_the_task_awaiting_it() {
    let runtime = Runtime::multi_thread(2).unwrap();
    let (started_tx, started_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
    let mut task = runtime.handle().spawn(async move {
        started_tx.send(()).unwrap();
        // Blocks the worker inside the poll, so the abort finds the future running and its drop has to wait.
        release_rx.recv().unwrap();
        pending::<()>().await;
    });
    started_rx.recv().unwrap();
    task.abort();

    let wakes = Arc::new(Wakes::default());
    let waker = Waker::from(Arc::clone(&wakes));
    assert!(
        Pin::new(&mut task)
            .poll(&mut Context::from_waker(&waker))
            .is_pending()
    );
    assert!(!task.is_finished(), "the future is still running");

    release_tx.send(()).unwrap();
    for _ in 0..2000 {
        if wakes.count() > 0 {
            break;
        }
        settle(&runtime, Duration::from_millis(1));
    }
    assert!(
        wakes.count() > 0,
        "the task awaiting the handle was never woken"
    );
    assert!(matches!(
        Pin::new(&mut task).poll(&mut Context::from_waker(&waker)),
        Poll::Ready(Err(error)) if error.is_cancelled()
    ));
}

#[test]
#[should_panic(expected = "polled after it returned its result")]
fn polling_a_handle_again_after_it_returned_panics() {
    let runtime = Runtime::multi_thread(1).unwrap();
    let mut task = runtime.handle().spawn(async { 1u8 });
    assert!(matches!((&mut task).await_ready(&runtime), Ok(1)));
    let _ = Pin::new(&mut task).poll(&mut Context::from_waker(Waker::noop()));
}

trait AwaitReady<T> {
    fn await_ready(self, runtime: &Runtime) -> Result<T, JoinError>;
}

impl<T> AwaitReady<T> for &mut JoinHandle<T> {
    fn await_ready(self, runtime: &Runtime) -> Result<T, JoinError> {
        runtime.block_on(self)
    }
}

#[test]
fn a_panic_is_reported_with_its_message_and_the_worker_survives() {
    let runtime = Runtime::multi_thread(1).unwrap();
    let handle = runtime.handle();
    let task: JoinHandle<()> = handle.spawn(async { panic!("expected: executor task") });
    match runtime.block_on(task) {
        Err(JoinError::Panicked(payload)) => {
            assert_eq!(payload.message(), Some("expected: executor task"))
        }
        other => panic!("expected a panic, got {other:?}"),
    }
    assert_eq!(runtime.block_on(handle.spawn(async { 5 })).unwrap(), 5);
}

#[test]
fn a_future_dropped_by_an_abort_sees_its_runtime_handle() {
    let runtime = Runtime::multi_thread(2).unwrap();
    let watch = DropWatch::default();
    let task = pending_task(&runtime.handle(), watch.guard());
    settle(&runtime, Duration::from_millis(5));
    task.abort();
    assert_cancelled(runtime.block_on(task));
    assert!(
        watch.saw_handle.load(Ordering::SeqCst),
        "no runtime handle was current while the future dropped"
    );
}

#[test]
fn shutdown_cancels_pending_tasks_and_drops_their_futures_with_the_handle_current() {
    let mut runtime = Runtime::multi_thread(2).unwrap();
    let handle = runtime.handle();
    let watch = DropWatch::default();
    let tasks: Vec<_> = (0..8)
        .map(|_| pending_task(&handle, watch.guard()))
        .collect();
    settle(&runtime, Duration::from_millis(5));

    runtime.shutdown();

    assert_eq!(watch.drops(), 8, "shutdown left futures alive");
    assert!(watch.saw_handle.load(Ordering::SeqCst));
    for task in tasks {
        assert!(task.is_finished());
        assert_cancelled(async_io::block_on(task));
    }
}

#[test]
fn a_task_spawned_after_shutdown_is_cancelled() {
    let mut runtime = Runtime::multi_thread(1).unwrap();
    let handle = runtime.handle();
    runtime.shutdown();
    let watch = DropWatch::default();
    let task = handle.spawn({
        let guard = watch.guard();
        async move {
            let _guard = guard;
        }
    });
    assert_cancelled(async_io::block_on(task));
    assert_eq!(watch.drops(), 1);
}

#[test]
fn dropping_a_handle_detaches_the_task_and_shutdown_still_cancels_it() {
    let mut runtime = Runtime::multi_thread(2).unwrap();
    let watch = DropWatch::default();
    drop(pending_task(&runtime.handle(), watch.guard()));
    settle(&runtime, Duration::from_millis(5));
    assert_eq!(watch.drops(), 0, "dropping the handle cancelled the task");
    runtime.shutdown();
    assert_eq!(watch.drops(), 1);
}

#[test]
fn the_shared_state_of_a_completed_output_is_not_held_by_the_runtime() {
    let runtime = Runtime::multi_thread(2).unwrap();
    let value = Arc::new(Mutex::new(0u8));
    let held = Arc::clone(&value);
    let task = runtime.handle().spawn(async move { held });
    let returned = runtime.block_on(task).unwrap();
    drop(returned);
    assert_eq!(
        Arc::strong_count(&value),
        1,
        "the executor kept the task's output alive"
    );
}

/// A future that is not `Unpin` does not make its handle so.
#[test]
fn the_handle_is_unpin_and_thread_safe_whatever_the_output_is() {
    fn check<T: Unpin + Send + Sync>() {}
    check::<JoinHandle<std::marker::PhantomPinned>>();
}

#[test]
fn a_finished_task_never_reports_unfinished_while_it_is_aborted() {
    let runtime = Runtime::multi_thread(2).unwrap();
    let handle = runtime.handle();
    for _ in 0..2000 {
        let task = handle.spawn(async { 3u8 });
        while !task.is_finished() {
            thread::yield_now();
        }
        let aborted = AtomicBool::new(false);
        thread::scope(|scope| {
            scope.spawn(|| {
                task.abort();
                aborted.store(true, Ordering::SeqCst);
            });
            while !aborted.load(Ordering::SeqCst) {
                assert!(task.is_finished(), "a finished task reported unfinished");
            }
        });
        assert_eq!(runtime.block_on(task).unwrap(), 3);
    }
}

/// Shutdown on each flavour drops pending tasks, and a task whose destructor spawns does not deadlock it.
#[test]
fn a_destructor_that_spawns_during_shutdown_does_not_deadlock() {
    struct SpawnOnDrop(turul_rt_core::RuntimeHandle);
    impl Drop for SpawnOnDrop {
        fn drop(&mut self) {
            drop(self.0.spawn(async {}));
        }
    }
    for flavour in ["multi-thread", "current-thread"] {
        let (done, finished) = std::sync::mpsc::channel();
        // A hang is a failure, so the shutdown runs on a thread this test can abandon.
        #[allow(clippy::disallowed_methods)]
        std::thread::spawn(move || {
            let mut runtime = match flavour {
                "multi-thread" => Runtime::multi_thread(2).unwrap(),
                _ => Runtime::current_thread().unwrap(),
            };
            let handle = runtime.handle();
            let guard = SpawnOnDrop(handle.clone());
            let pending = handle.spawn(async move {
                let _guard = guard;
                std::future::pending::<()>().await;
            });
            runtime.shutdown();
            let _ = done.send(async_io::block_on(pending).is_err());
        });
        let cancelled = finished
            .recv_timeout(std::time::Duration::from_secs(10))
            .unwrap_or_else(|_| panic!("shutdown deadlocked on {flavour}"));
        assert!(
            cancelled,
            "the pending task must report cancelled on {flavour}"
        );
    }
}

/// The flavours differ in who runs tasks, so each path of shutdown is checked on both.
#[test]
fn shutdown_cancels_pending_tasks_and_refuses_new_ones_on_both_flavours() {
    for runtime in [
        Runtime::multi_thread(2).unwrap(),
        Runtime::current_thread().unwrap(),
    ] {
        let mut runtime = runtime;
        let handle = runtime.handle();
        let pending = handle.spawn(std::future::pending::<()>());
        runtime.shutdown();
        assert!(async_io::block_on(pending).is_err());
        assert!(async_io::block_on(handle.spawn(async {})).is_err());
        runtime.shutdown();
    }
}

#[turul_rt::test(runtime = turul_rt_native::Runtime)]
async fn the_test_macro_runs_on_the_current_thread_flavour() {
    assert_eq!(
        turul_rt_core::RuntimeHandle::current()
            .spawn(async { 3 })
            .await
            .unwrap(),
        3
    );
}

#[turul_rt::test(runtime = turul_rt_native::Runtime, worker_threads = 2)]
async fn the_test_macro_runs_on_worker_threads() {
    assert_eq!(
        turul_rt_core::RuntimeHandle::current()
            .spawn(async { 4 })
            .await
            .unwrap(),
        4
    );
}

#[test]
fn a_paused_clock_is_unsupported() {
    use turul_rt_core::testing::{TestOptions, TestRuntime};
    let mut options = TestOptions::default();
    options.start_paused = true;
    let error = <Runtime as TestRuntime>::new(&options)
        .err()
        .expect("a paused clock is refused");
    assert_eq!(error.kind(), std::io::ErrorKind::Unsupported);
}
