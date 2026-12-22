//! `#[turul_rt::test]` with this backend's runtime. The attribute belongs to the facade, which is published after this
//! crate, so the package leaves this file out.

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
