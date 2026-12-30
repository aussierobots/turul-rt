//! The facade on each WebAssembly target, from the same imports as anywhere else.

#![cfg(target_arch = "wasm32")]

use std::cell::Cell;
use std::io;
use std::net::{Ipv4Addr, SocketAddr};

use turul_rt::prelude::*;
use turul_rt_core::conformance::CHECKS;

/// Every way of building a runtime that has a meaning here, and what each refusal names.
fn settings() {
    for builder in [
        Runtime::builder(),
        Runtime::builder().backend("wasm"),
        Runtime::builder().current_thread(),
        // Another backend's settings, passed over here so that a program tuned for it runs.
        Runtime::builder()
            .scheduler("worker-local")
            .driver("mio-few")
            .turn("tasks:64")
            .admit_shared(false),
    ] {
        assert_eq!(builder.build().map(|r| r.backend()).ok(), Some("wasm"));
    }
    for (builder, named) in [
        (Runtime::builder().backend("native"), "native"),
        (Runtime::builder().backend("tokio"), "tokio"),
        (Runtime::builder().worker_threads(2), "worker threads"),
        (Runtime::builder().profile("mixed-compute"), "profile"),
    ] {
        let error = builder.build().map(|_| ()).expect_err(named);
        assert!(error.to_string().contains(named), "{error}");
    }
}

async fn there_are_no_sockets(runtime: &Runtime) {
    let error = runtime
        .net()
        .bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))
        .await
        .map(|_| ())
        .expect_err("a socket");
    assert_eq!(error.kind(), io::ErrorKind::Unsupported);
}

/// The runtime contract's checks that these targets can run. A panic aborts on `wasm32`, so the check that a panic is
/// reported cannot.
async fn keeps_the_contract(handle: &RuntimeHandle) {
    let checks = CHECKS.iter().filter(|check| check.name != "check_panic");
    for check in checks {
        (check.run)(handle).await;
    }
}

/// The functions on the current runtime, run inside a task so that there is one.
async fn the_everyday_functions_work() {
    let task = spawn(async {
        sleep(Duration::from_millis(5)).await;
        42
    });
    let answer = timeout(Duration::from_secs(5), task).await;
    assert_eq!(answer.expect("in time").expect("finished"), 42);

    let deadline = RuntimeHandle::current().now() + Duration::from_millis(5);
    sleep_until(deadline).await;
    assert!(RuntimeHandle::current().now() >= deadline);

    let late = timeout(Duration::from_millis(5), sleep(Duration::from_secs(60))).await;
    assert_eq!(late, Err(Elapsed));

    let refused = spawn_blocking(|| ()).map(|_| ());
    assert!(
        matches!(refused, Err(turul_rt::SpawnBlockingError::Unsupported)),
        "{refused:?}"
    );
}

thread_local! {
    /// How far the body of the `main` below has got.
    static STAGE: Cell<u32> = const { Cell::new(0) };
}

mod application {
    use turul_rt::prelude::*;

    #[turul_rt::main]
    pub async fn main() {
        let handle = RuntimeHandle::current();
        handle
            .sleep_until(handle.now() + Duration::from_millis(10))
            .await;
        let spawned = RuntimeHandle::current().spawn(async { 2 });
        super::STAGE.set(spawned.await.expect("joined"));
    }
}

#[cfg(target_os = "unknown")]
mod failing {
    #[turul_rt::main]
    pub async fn main() -> Result<(), String> {
        Err("this main failed".to_owned())
    }
}

#[cfg(target_env = "p2")]
mod wasi {
    use super::*;

    #[test]
    fn settings_are_refused_or_passed_over() {
        settings();
        let runtime = Runtime::builder().build().expect("a runtime");
        runtime.block_on(there_are_no_sockets(&runtime));
    }

    #[test]
    fn the_runtime_keeps_the_contract() {
        let runtime = Runtime::builder().build().expect("a runtime");
        runtime.block_on(keeps_the_contract(&runtime.handle()));
    }

    #[test]
    fn everyday_work_needs_no_handle() {
        let runtime = Runtime::builder().build().expect("a runtime");
        let task = runtime.handle().spawn(the_everyday_functions_work());
        runtime.block_on(task).expect("they work");
    }

    #[test]
    fn main_runs_its_body_to_the_end() {
        application::main();
        assert_eq!(STAGE.get(), 2);
    }
}

#[cfg(target_os = "unknown")]
mod browser {
    use super::*;
    use gloo_timers::future::TimeoutFuture;
    use wasm_bindgen_test::{wasm_bindgen_test, wasm_bindgen_test_configure};

    wasm_bindgen_test_configure!(run_in_browser);

    #[wasm_bindgen_test]
    async fn settings_are_refused_or_passed_over() {
        settings();
        let runtime = Runtime::builder().build().expect("a runtime");
        there_are_no_sockets(&runtime).await;
    }

    #[wasm_bindgen_test]
    async fn the_runtime_keeps_the_contract() {
        let runtime = Runtime::builder().build().expect("a runtime");
        keeps_the_contract(&runtime.handle()).await;
    }

    #[wasm_bindgen_test]
    async fn everyday_work_needs_no_handle() {
        let runtime = Runtime::builder().build().expect("a runtime");
        let task = runtime.handle().spawn(the_everyday_functions_work());
        task.await.expect("they work");
    }

    /// Keeps what nothing else handles, so that the test can read it and the runner does not see it.
    const KEEP_REJECTIONS: &str = "globalThis.rejected = ''; \
        globalThis.addEventListener('unhandledrejection', \
        event => { globalThis.rejected += event.reason.message; event.preventDefault(); });";

    #[wasm_bindgen_test]
    async fn an_error_from_main_is_reported() {
        js_sys::Function::new_no_args(KEEP_REJECTIONS)
            .call0(&js_sys::global())
            .expect("listening");
        assert!(
            failing::main().is_ok(),
            "it returns before its body has run"
        );
        TimeoutFuture::new(200).await;
        let rejected = js_sys::Reflect::get(&js_sys::global(), &"rejected".into())
            .expect("readable")
            .as_string()
            .expect("a string");
        assert_eq!(rejected, "Error: \"this main failed\"");
    }

    #[wasm_bindgen_test]
    async fn main_returns_first_and_its_body_runs_on() {
        application::main();
        assert_eq!(STAGE.get(), 0);
        TimeoutFuture::new(200).await;
        assert_eq!(STAGE.get(), 2);
    }
}
