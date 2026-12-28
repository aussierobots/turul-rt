//! Blocking jobs as the contract has them, on a backend whose pool gets plain threads, or none.

use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::task::{Context, Poll, Wake, Waker};

use turul_rt_core::{
    Backend, BlockingLimits, BlockingPool, BoxFuture, Duration, ErasedTask, Instant, JoinError,
    JoinHandle, RuntimeHandle, SpawnBlockingError, SystemTime,
};

struct Pooled(Option<BlockingPool>);

impl Backend for Pooled {
    fn spawn(&self, _task: ErasedTask) {
        unreachable!("these tests spawn no tasks");
    }

    fn blocking_pool(&self) -> Option<&BlockingPool> {
        self.0.as_ref()
    }

    fn sleep_until(&self, _deadline: Instant) -> BoxFuture<'static, ()> {
        Box::pin(async {})
    }

    // A backend reads the clocks; clippy.toml forbids it elsewhere.
    #[allow(clippy::disallowed_methods)]
    fn now(&self) -> Instant {
        Instant::now()
    }

    #[allow(clippy::disallowed_methods)]
    fn wall_now(&self) -> SystemTime {
        SystemTime::now()
    }
}

type Work = Box<dyn FnOnce() + Send>;

fn on_a_thread(work: Work) -> std::io::Result<()> {
    #[allow(clippy::disallowed_methods)]
    std::thread::spawn(work);
    Ok(())
}

fn limits(threads: usize, waiting: usize) -> BlockingLimits {
    let mut limits = BlockingLimits::default();
    limits.max_threads = threads;
    limits.max_waiting_jobs = waiting;
    limits.idle_timeout = Duration::from_millis(20);
    limits.shutdown_grace = Duration::from_millis(100);
    limits
}

fn runtime(threads: usize, waiting: usize) -> (RuntimeHandle, BlockingPool) {
    let pool = BlockingPool::new(limits(threads, waiting), on_a_thread);
    (RuntimeHandle::new(Pooled(Some(pool.clone()))), pool)
}

/// Waits for a handle without a runtime, failing after ten seconds.
fn wait<T>(mut join: JoinHandle<T>) -> Result<T, JoinError> {
    struct Unpark(std::thread::Thread);
    impl Wake for Unpark {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }
    }
    let waker = Waker::from(Arc::new(Unpark(std::thread::current())));
    let mut cx = Context::from_waker(&waker);
    for _ in 0..1000 {
        if let Poll::Ready(result) = Pin::new(&mut join).poll(&mut cx) {
            return result;
        }
        std::thread::park_timeout(Duration::from_millis(10));
    }
    panic!("the job did not end");
}

/// A job that has started and ends when the sender is used or dropped.
fn held(handle: &RuntimeHandle) -> (mpsc::Sender<()>, JoinHandle<()>) {
    let (started, has_started) = mpsc::channel();
    let (release, released) = mpsc::channel();
    let join = handle
        .spawn_blocking(move || {
            started.send(()).unwrap();
            let _ = released.recv();
        })
        .unwrap();
    has_started
        .recv_timeout(Duration::from_secs(10))
        .expect("the job started");
    (release, join)
}

/// A job that counts how often it ran.
fn counting(ran: &Arc<AtomicUsize>) -> impl FnOnce() + Send + 'static {
    let ran = Arc::clone(ran);
    move || {
        ran.fetch_add(1, Ordering::SeqCst);
    }
}

#[test]
fn a_job_runs_and_returns_on_a_thread_of_its_own() {
    let (handle, _pool) = runtime(1, 0);
    let here = std::thread::current().id();
    let join = handle
        .spawn_blocking(move || std::thread::current().id() != here)
        .unwrap();
    assert!(wait(join).unwrap());
}

#[test]
fn a_job_over_the_limit_is_refused_at_once() {
    let (handle, _pool) = runtime(1, 1);
    let ran = Arc::default();
    let (release, first) = held(&handle);
    let second = handle.spawn_blocking(counting(&ran)).unwrap();
    let refused = handle.spawn_blocking(counting(&ran));
    assert!(matches!(refused, Err(SpawnBlockingError::Full { max: 2 })));
    drop(release);
    wait(first).unwrap();
    wait(second).unwrap();
    assert_eq!(ran.load(Ordering::SeqCst), 1);
    wait(handle.spawn_blocking(|| ()).unwrap()).unwrap();
}

#[test]
fn a_waiting_job_that_is_aborted_leaves_at_once_and_never_runs() {
    let (handle, _pool) = runtime(1, 1);
    let ran = Arc::default();
    let (release, first) = held(&handle);
    let waiting = handle.spawn_blocking(counting(&ran)).unwrap();
    waiting.abort();
    // Its handle reports it and its place is free while the only thread is still held.
    assert!(matches!(wait(waiting), Err(JoinError::Cancelled)));
    let next = handle.spawn_blocking(|| ()).unwrap();
    drop(release);
    wait(first).unwrap();
    wait(next).unwrap();
    assert_eq!(ran.load(Ordering::SeqCst), 0);
}

#[test]
fn a_waiting_job_whose_scope_is_cancelled_leaves_at_once_and_never_runs() {
    let (handle, _pool) = runtime(1, 1);
    let ran = Arc::default();
    let (release, first) = held(&handle);
    let scope = handle.scope();
    let waiting = scope.spawn_blocking(counting(&ran)).unwrap();
    scope.cancel();
    assert!(matches!(wait(waiting), Err(JoinError::Cancelled)));
    let next = handle.spawn_blocking(|| ()).unwrap();
    let late = scope.handle().spawn_blocking(counting(&ran)).unwrap();
    assert!(matches!(wait(late), Err(JoinError::Cancelled)));
    drop(release);
    wait(first).unwrap();
    wait(next).unwrap();
    assert_eq!(ran.load(Ordering::SeqCst), 0);
}

#[test]
fn a_started_job_runs_to_its_end_whatever_is_aborted_or_cancelled() {
    let (handle, _pool) = runtime(1, 0);
    let scope = handle.scope();
    let seen = scope.handle();
    let (started, has_started) = mpsc::channel();
    let (release, released) = mpsc::channel::<()>();
    let join = scope
        .spawn_blocking(move || {
            started.send(()).unwrap();
            let _ = released.recv();
            seen.is_cancelled()
        })
        .unwrap();
    has_started.recv().unwrap();
    join.abort();
    scope.cancel();
    release.send(()).unwrap();
    assert!(wait(join).unwrap(), "the job saw the cancellation itself");
}

#[test]
fn a_panic_is_reported_and_the_thread_serves_the_next_job_with_its_runtime() {
    let (handle, _pool) = runtime(1, 1);
    let failed = handle
        .spawn_blocking(|| -> () { panic!("on purpose") })
        .unwrap();
    let own = handle.spawn_blocking(RuntimeHandle::current).unwrap();
    assert!(matches!(wait(failed), Err(JoinError::Panicked(_))));
    assert_eq!(wait(own).unwrap(), handle);
}

#[test]
fn a_job_that_spawns_another_is_refused_or_queued_and_never_waits_for_a_place() {
    for (waiting, accepted) in [(0, false), (1, true)] {
        let (handle, _pool) = runtime(1, waiting);
        let inner = handle.clone();
        let outer = handle
            .spawn_blocking(move || inner.spawn_blocking(|| 7))
            .unwrap();
        match wait(outer).unwrap() {
            Ok(join) => {
                assert!(accepted);
                assert_eq!(wait(join).unwrap(), 7);
            }
            Err(error) => assert!(!accepted && matches!(error, SpawnBlockingError::Full { .. })),
        }
    }
}

#[test]
fn a_thread_that_cannot_be_started_refuses_the_job_and_it_never_runs() {
    // The work is kept although the start is reported as failed, as a shared pool may keep it.
    let kept: Arc<Mutex<Vec<Work>>> = Arc::default();
    let working = Arc::new(AtomicUsize::new(0));
    let (keep, works) = (Arc::clone(&kept), Arc::clone(&working));
    let pool = BlockingPool::new(limits(1, 0), move |work| {
        if works.load(Ordering::SeqCst) == 0 {
            keep.lock().unwrap().push(work);
            return Err(std::io::Error::other("no threads"));
        }
        on_a_thread(work)
    });
    let handle = RuntimeHandle::new(Pooled(Some(pool)));
    let ran = Arc::default();
    let refused = handle.spawn_blocking(counting(&ran));
    assert!(matches!(refused, Err(SpawnBlockingError::NoThread(_))));
    working.store(1, Ordering::SeqCst);
    wait(handle.spawn_blocking(counting(&ran)).unwrap()).unwrap();
    for work in kept.lock().unwrap().drain(..) {
        work();
    }
    assert_eq!(ran.load(Ordering::SeqCst), 1);
    wait(handle.spawn_blocking(counting(&ran)).unwrap()).unwrap();
}

#[test]
fn an_idle_thread_ends_and_a_later_job_gets_a_new_one() {
    let (handle, _pool) = runtime(1, 0);
    let thread = || {
        wait(
            handle
                .spawn_blocking(|| std::thread::current().id())
                .unwrap(),
        )
        .unwrap()
    };
    let first = thread();
    std::thread::sleep(Duration::from_millis(300));
    assert_ne!(thread(), first);
}

#[test]
fn closing_discards_the_waiting_jobs_and_waits_no_longer_than_the_grace_for_a_running_one() {
    let (handle, pool) = runtime(1, 1);
    let ran = Arc::default();
    let (release, stuck) = held(&handle);
    let waiting = handle.spawn_blocking(counting(&ran)).unwrap();
    pool.close();
    assert!(matches!(wait(waiting), Err(JoinError::Cancelled)));
    let late = handle.spawn_blocking(counting(&ran)).unwrap();
    assert!(matches!(wait(late), Err(JoinError::Cancelled)));
    assert!(!pool.wait(), "the running job outlasts the grace");
    drop(release);
    wait(stuck).unwrap();
    assert!(pool.wait());
    assert_eq!(ran.load(Ordering::SeqCst), 0);
}

#[test]
fn a_job_that_shuts_the_pool_down_does_not_wait_for_itself() {
    let (handle, pool) = runtime(1, 0);
    pool.set_shutdown_grace(Duration::from_secs(600));
    let own = pool.clone();
    let join = handle
        .spawn_blocking(move || {
            own.close();
            own.wait()
        })
        .unwrap();
    assert!(!wait(join).unwrap(), "it is itself still running");
}

#[test]
fn a_backend_with_no_thread_for_it_says_so() {
    let handle = RuntimeHandle::new(Pooled(None));
    assert!(matches!(
        handle.spawn_blocking(|| ()),
        Err(SpawnBlockingError::Unsupported)
    ));
    assert!(matches!(
        handle.scope().spawn_blocking(|| ()),
        Err(SpawnBlockingError::Unsupported)
    ));
}

#[test]
fn a_place_is_free_by_the_time_the_handle_has_its_result() {
    // Woken on the job's own thread as the result is delivered, which is the earliest anyone can see it.
    struct Again(RuntimeHandle, Mutex<Option<bool>>);
    impl Wake for Again {
        fn wake(self: Arc<Self>) {
            *self.1.lock().unwrap() = Some(self.0.spawn_blocking(|| ()).is_ok());
        }
    }
    let (handle, _pool) = runtime(1, 0);
    let (release, released) = mpsc::channel::<()>();
    let mut join = handle
        .spawn_blocking(move || {
            let _ = released.recv();
        })
        .unwrap();
    let again = Arc::new(Again(handle.clone(), Mutex::new(None)));
    let waker = Waker::from(Arc::clone(&again));
    assert!(
        Pin::new(&mut join)
            .poll(&mut Context::from_waker(&waker))
            .is_pending()
    );
    release.send(()).unwrap();
    wait_for(|| again.1.lock().unwrap().is_some());
    assert_eq!(*again.1.lock().unwrap(), Some(true));
}

fn wait_for(done: impl Fn() -> bool) {
    for _ in 0..1000 {
        if done() {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("it did not happen");
}

#[test]
fn a_job_accepted_while_a_thread_is_still_starting_is_not_left_when_the_start_fails() {
    // The first start is held until the second job has been offered, and then fails.
    let (entered, in_start) = mpsc::channel();
    let (release, released) = mpsc::channel::<()>();
    let held_start = Mutex::new(Some((entered, released)));
    let pool = BlockingPool::new(limits(1, 1), move |work| {
        let first = held_start.lock().unwrap().take();
        let Some((entered, released)) = first else {
            return on_a_thread(work);
        };
        entered.send(()).unwrap();
        released.recv().unwrap();
        Err(std::io::Error::other("no threads"))
    });
    let handle = RuntimeHandle::new(Pooled(Some(pool)));
    let offer = |handle: RuntimeHandle| {
        #[allow(clippy::disallowed_methods)]
        std::thread::spawn(move || handle.spawn_blocking(|| 7))
    };
    let first = offer(handle.clone());
    in_start.recv().unwrap();
    let second = offer(handle);
    std::thread::sleep(Duration::from_millis(100));
    release.send(()).unwrap();
    assert!(matches!(
        first.join().unwrap(),
        Err(SpawnBlockingError::NoThread(_))
    ));
    // Accepted means it runs.
    let accepted = second.join().unwrap().expect("a thread could be started");
    assert_eq!(wait(accepted).unwrap(), 7);
}

#[test]
fn cancelled_jobs_that_no_thread_has_destroyed_are_bounded() {
    // One thread, held by a job, and no other to be had: nothing but the pool's callers can destroy.
    let started = AtomicUsize::new(0);
    let pool = BlockingPool::new(limits(1, 1), move |work| {
        if started.fetch_add(1, Ordering::SeqCst) == 0 {
            return on_a_thread(work);
        }
        Err(std::io::Error::other("no threads"))
    });
    let handle = RuntimeHandle::new(Pooled(Some(pool)));
    let (release, first) = held(&handle);
    let retained = Arc::new(());
    for _ in 0..100 {
        let owned = Arc::clone(&retained);
        let join = handle
            .spawn_blocking(move || drop(owned))
            .expect("its place was freed by the cancellation before");
        join.abort();
    }
    // At most as many as the limits admit, waiting to be destroyed.
    let kept = Arc::strong_count(&retained) - 1;
    assert!(kept <= 2, "{kept} cancelled jobs are kept");
    drop(release);
    wait(first).unwrap();
}
