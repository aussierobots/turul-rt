//! The contract's behaviour on each WebAssembly target: the same checks, driven by the engine of the target.

#![cfg(target_arch = "wasm32")]

use std::cell::Cell;
use std::rc::Rc;

use turul_rt_core::{CancellationToken, Duration, JoinError, RuntimeHandle};
use turul_rt_wasm::Runtime;

/// Sets its flag when dropped, which is how a task shows that it was released.
struct Released(Rc<Cell<bool>>);

impl Drop for Released {
    fn drop(&mut self) {
        self.0.set(true);
    }
}

fn flag() -> (Rc<Cell<bool>>, Released) {
    let flag = Rc::new(Cell::new(false));
    (Rc::clone(&flag), Released(flag))
}

async fn spawns_sleeps_and_joins(handle: RuntimeHandle) {
    let started = handle.now();
    let spawned = handle.spawn(async {
        let current = RuntimeHandle::current();
        current
            .sleep_until(current.now() + Duration::from_millis(20))
            .await;
        7
    });
    assert_eq!(spawned.await.ok(), Some(7));
    assert!(handle.now().duration_since(started) >= Duration::from_millis(20));
    assert!(handle.wall_now().elapsed().is_ok());
}

async fn times_out_abort_and_scope(handle: RuntimeHandle) {
    let slow = handle.sleep_until(handle.now() + Duration::from_secs(30));
    assert!(
        handle
            .timeout(Duration::from_millis(5), slow)
            .await
            .is_err()
    );

    let (released, guard) = flag();
    let sleeper = handle.clone();
    let task = handle.spawn(async move {
        let _guard = guard;
        sleeper
            .sleep_until(sleeper.now() + Duration::from_secs(30))
            .await;
    });
    task.abort();
    assert!(matches!(task.await, Err(JoinError::Cancelled)));
    assert!(released.get());

    let token = CancellationToken::new();
    let waiter = token.clone();
    let waited = handle.spawn(async move { waiter.cancelled().await });
    token.cancel();
    assert!(waited.await.is_ok());

    let scope = handle.scope();
    let (released, guard) = flag();
    let child = scope.spawn(async move {
        let _guard = guard;
        std::future::pending::<()>().await;
    });
    scope.cancel();
    assert!(child.await.is_err());
    assert!(released.get());
}

#[cfg(target_env = "p2")]
mod wasi {
    use super::*;

    #[test]
    fn tasks_timers_and_cancellation() {
        let runtime = Runtime::new();
        let handle = runtime.handle();
        runtime.block_on(spawns_sleeps_and_joins(handle.clone()));
        let began = handle.now();
        runtime.block_on(times_out_abort_and_scope(handle.clone()));
        // `block_on` returns only once the host has nothing pending, so the timed-out 30 s sleep was released.
        assert!(handle.now().duration_since(began) < Duration::from_secs(5));
    }

    /// The task is aborted only once its sleep has been polled, so that the host holds its timer.
    #[test]
    fn an_aborted_task_releases_the_timer_the_host_holds() {
        let runtime = Runtime::new();
        let handle = runtime.handle();
        let (released, guard) = flag();
        let armed = Rc::new(Cell::new(false));
        let began = handle.now();
        runtime.block_on(async {
            let sleeper = handle.clone();
            let polled = Rc::clone(&armed);
            let task = handle.spawn(async move {
                let _guard = guard;
                let deadline = sleeper.now() + Duration::from_secs(30);
                let mut sleep = std::pin::pin!(sleeper.sleep_until(deadline));
                std::future::poll_fn(|cx| {
                    let poll = sleep.as_mut().poll(cx);
                    polled.set(true);
                    poll
                })
                .await;
            });
            while !armed.get() {
                handle
                    .sleep_until(handle.now() + Duration::from_millis(1))
                    .await;
            }
            task.abort();
            assert!(matches!(task.await, Err(JoinError::Cancelled)));
        });
        assert!(released.get());
        // `block_on` returns only once the host has nothing pending.
        assert!(handle.now().duration_since(began) < Duration::from_secs(5));
    }

    #[test]
    fn a_task_spawned_outside_block_on_runs_in_the_next() {
        let runtime = Runtime::new();
        let spawned = runtime.handle().spawn(async { 3 });
        assert_eq!(runtime.block_on(spawned).ok(), Some(3));
    }

    #[test]
    fn block_on_cancels_what_is_still_running_and_does_not_wait_for_it() {
        let runtime = Runtime::new();
        let handle = runtime.handle();
        let (released, guard) = flag();
        let started = handle.now();
        let mut detached = None;
        runtime.block_on(async {
            let sleeper = handle.clone();
            detached = Some(handle.spawn(async move {
                let _guard = guard;
                sleeper
                    .sleep_until(sleeper.now() + Duration::from_secs(30))
                    .await;
            }));
        });
        let detached = detached.expect("spawned");
        assert!(handle.now().duration_since(started) < Duration::from_secs(5));
        assert!(released.get());
        assert!(matches!(
            runtime.block_on(detached),
            Err(JoinError::Cancelled)
        ));
        assert_eq!(runtime.block_on(handle.spawn(async { 1 })).ok(), Some(1));
    }

    #[test]
    fn a_task_spawned_after_the_runtime_has_gone_is_cancelled() {
        let runtime = Runtime::new();
        let handle = runtime.handle();
        drop(runtime);
        let (released, guard) = flag();
        let task = handle.spawn(async move {
            let _guard = guard;
        });
        assert!(released.get());
        assert!(matches!(
            Runtime::new().block_on(task),
            Err(JoinError::Cancelled)
        ));
    }

    #[test]
    fn dropping_the_runtime_releases_what_has_not_run() {
        let runtime = Runtime::new();
        let (released, guard) = flag();
        runtime.handle().spawn(async move {
            let _guard = guard;
        });
        drop(runtime);
        assert!(released.get());
    }
}

#[cfg(target_os = "unknown")]
mod browser {
    use super::*;
    use wasm_bindgen_test::{wasm_bindgen_test, wasm_bindgen_test_configure};

    wasm_bindgen_test_configure!(run_in_browser);

    #[wasm_bindgen_test]
    async fn tasks_timers_and_cancellation() {
        let runtime = Runtime::new();
        spawns_sleeps_and_joins(runtime.handle()).await;
        times_out_abort_and_scope(runtime.handle()).await;
    }

    /// Counts the timers the host is told to clear.
    const COUNT_CLEARED: &str = "globalThis.cleared = 0; \
        const clear = globalThis.clearTimeout.bind(globalThis); \
        globalThis.clearTimeout = id => { globalThis.cleared += 1; return clear(id); };";

    fn cleared() -> f64 {
        js_sys::Reflect::get(&js_sys::global(), &"cleared".into())
            .expect("readable")
            .as_f64()
            .expect("a number")
    }

    #[wasm_bindgen_test]
    async fn an_aborted_task_clears_its_timer() {
        js_sys::Function::new_no_args(COUNT_CLEARED)
            .call0(&js_sys::global())
            .expect("counting");
        let runtime = Runtime::new();
        let handle = runtime.handle();
        let sleeper = handle.clone();
        let task = handle.spawn(async move {
            sleeper
                .sleep_until(sleeper.now() + Duration::from_secs(30))
                .await;
        });
        // Long enough for the task to have set its timer.
        handle
            .sleep_until(handle.now() + Duration::from_millis(20))
            .await;
        let before = cleared();
        task.abort();
        assert!(matches!(task.await, Err(JoinError::Cancelled)));
        assert!(cleared() > before, "the timer was left with the host");
    }

    #[wasm_bindgen_test]
    async fn a_task_spawned_after_the_runtime_has_gone_is_cancelled() {
        let runtime = Runtime::new();
        let handle = runtime.handle();
        drop(runtime);
        let (released, guard) = flag();
        let task = handle.spawn(async move {
            let _guard = guard;
        });
        assert!(released.get());
        assert!(matches!(task.await, Err(JoinError::Cancelled)));
    }

    #[wasm_bindgen_test]
    async fn dropping_the_runtime_cancels_its_tasks() {
        let runtime = Runtime::new();
        let handle = runtime.handle();
        let (released, guard) = flag();
        let sleeper = handle.clone();
        let task = handle.spawn(async move {
            let _guard = guard;
            sleeper
                .sleep_until(sleeper.now() + Duration::from_secs(30))
                .await;
        });
        drop(runtime);
        assert!(matches!(task.await, Err(JoinError::Cancelled)));
        assert!(released.get());
    }
}
