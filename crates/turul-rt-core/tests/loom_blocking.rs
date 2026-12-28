//! Models of the blocking pool's admission, release and cancellation, checked under every thread interleaving by loom.
//! Run with `scripts/check-loom.sh`; without `--cfg loom` this file is empty.
//!
//! A lost wake-up shows as a deadlock: the thread that waits is parked and nothing wakes it.
#![cfg(loom)]

use loom::future::block_on;
use loom::sync::Arc;
use loom::sync::atomic::{AtomicUsize, Ordering};
use loom::thread;
use turul_rt_core::{
    Backend, BlockingLimits, BlockingPool, BoxFuture, Duration, ErasedTask, Instant, JoinError,
    RuntimeHandle, SpawnBlockingError, SystemTime,
};

struct Pooled(BlockingPool);

impl Backend for Pooled {
    fn spawn(&self, _task: ErasedTask) {
        unreachable!("these models spawn no tasks");
    }

    fn blocking_pool(&self) -> Option<&BlockingPool> {
        Some(&self.0)
    }

    fn sleep_until(&self, _deadline: Instant) -> BoxFuture<'static, ()> {
        Box::pin(async {})
    }

    #[allow(clippy::disallowed_methods)]
    fn now(&self) -> Instant {
        Instant::now()
    }

    #[allow(clippy::disallowed_methods)]
    fn wall_now(&self) -> SystemTime {
        SystemTime::now()
    }
}

/// A runtime whose threads are the model's. A thread ends as soon as it has nothing to do, as loom has no clock.
fn runtime(threads: usize, waiting: usize) -> RuntimeHandle {
    let mut limits = BlockingLimits::default();
    limits.max_threads = threads;
    limits.max_waiting_jobs = waiting;
    limits.idle_timeout = Duration::ZERO;
    RuntimeHandle::new(Pooled(BlockingPool::new(limits, |work| {
        thread::spawn(work);
        Ok(())
    })))
}

#[test]
fn a_job_aborted_as_it_starts_either_never_runs_or_reports_what_it_did() {
    loom::model(|| {
        let handle = runtime(1, 0);
        let ran = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&ran);
        let join = handle
            .spawn_blocking(move || counted.fetch_add(1, Ordering::SeqCst))
            .unwrap();
        join.abort();
        match block_on(join) {
            Ok(_) => assert_eq!(ran.load(Ordering::SeqCst), 1),
            Err(JoinError::Cancelled) => assert_eq!(ran.load(Ordering::SeqCst), 0),
            Err(other) => panic!("{other}"),
        }
        // Either way its place is free.
        let next = handle.spawn_blocking(|| ()).unwrap();
        block_on(next).unwrap();
    });
}

#[test]
fn a_place_released_while_another_is_asked_for_is_never_lost() {
    loom::model(|| {
        let handle = runtime(1, 0);
        let first = handle.spawn_blocking(|| ()).unwrap();
        let other = handle.clone();
        let asked = thread::spawn(move || match other.spawn_blocking(|| ()) {
            Ok(join) => block_on(join).unwrap(),
            Err(error) => assert!(matches!(error, SpawnBlockingError::Full { .. })),
        });
        block_on(first).unwrap();
        asked.join().unwrap();
        // Every job has ended, so the place is back.
        block_on(handle.spawn_blocking(|| ()).unwrap()).unwrap();
    });
}

#[test]
fn a_job_accepted_while_the_only_start_fails_still_runs() {
    loom::model(|| {
        let failed = Arc::new(AtomicUsize::new(0));
        let mut limits = BlockingLimits::default();
        limits.max_threads = 1;
        limits.max_waiting_jobs = 1;
        limits.idle_timeout = Duration::ZERO;
        let first = Arc::clone(&failed);
        let handle = RuntimeHandle::new(Pooled(BlockingPool::new(limits, move |work| {
            if first.fetch_add(1, Ordering::SeqCst) == 0 {
                return Err(std::io::Error::other("no threads"));
            }
            thread::spawn(work);
            Ok(())
        })));
        let offer = |handle: RuntimeHandle| match handle.spawn_blocking(|| ()) {
            // Accepted means it runs: a job left in the queue is a deadlock here.
            Ok(join) => block_on(join).unwrap(),
            Err(error) => assert!(matches!(error, SpawnBlockingError::NoThread(_))),
        };
        let other = handle.clone();
        let second = thread::spawn(move || offer(other));
        offer(handle);
        second.join().unwrap();
    });
}
