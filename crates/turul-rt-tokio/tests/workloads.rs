//! The conformance workloads that the benchmarks time, run briefly on both flavours so their own assertions are
//! exercised by the test suite.

use turul_rt_core::Duration;
use turul_rt_core::conformance;
use turul_rt_tokio::Runtime;

fn on_both_flavours(
    body: impl Fn(
        &turul_rt_core::RuntimeHandle,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + '_>>,
) {
    for runtime in [
        Runtime::multi_thread(2).expect("builds"),
        Runtime::current_thread().expect("builds"),
    ] {
        let handle = runtime.handle();
        runtime.block_on(body(&handle));
    }
}

#[test]
fn spawn_join_workload() {
    on_both_flavours(|h| Box::pin(conformance::spawn_join(h, 100)));
}

#[test]
fn pingpong_workload() {
    on_both_flavours(|h| Box::pin(conformance::pingpong(h, 200)));
}

#[test]
fn mpsc_transfer_workload() {
    on_both_flavours(|h| Box::pin(conformance::mpsc_transfer(h, 500, 16)));
}

#[test]
fn sleep_lateness_workload_reports_a_non_negative_lateness() {
    on_both_flavours(|h| {
        Box::pin(async move {
            let _late: Duration = conformance::sleep_lateness(h, Duration::from_millis(5)).await;
        })
    });
}

#[test]
fn cancel_to_observe_workload_returns_a_duration() {
    on_both_flavours(|h| {
        Box::pin(async move {
            let _taken = conformance::cancel_to_observe(h, Duration::from_millis(5)).await;
        })
    });
}
