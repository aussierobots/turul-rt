//! The driver's checks, tested: against a correct server every workload passes, and against a server that answers
//! wrongly on purpose, or not at all, the run reports the failures.

use std::time::Duration;

use turul_rt_concurrency::{Fault, Report, Runtime, Workload, drive, start};

fn run(fault: Fault, workload: Workload, seconds: u64) -> Report {
    let runtime = Runtime::multi_thread(4).expect("a runtime");
    let handle = runtime.handle();
    runtime.block_on(async {
        let (server, _) = start(&handle, fault, true).await.expect("a server");
        let report = drive(
            handle.clone(),
            server.local_addr(),
            workload,
            8,
            seconds,
            Duration::ZERO,
            Duration::ZERO,
        )
        .await;
        server.shutdown(Duration::from_secs(5)).await;
        report
    })
}

fn passes(workload: Workload, seconds: u64) {
    let report = run(Fault::None, workload, seconds);
    assert_eq!(
        report.failures(),
        0,
        "{workload:?}: {:?}",
        report.first_details
    );
    assert_eq!(
        report.server_live_after,
        Some(0),
        "{workload:?} left handlers running"
    );
    assert!(
        report.operations > 0 || report.events > 0,
        "{workload:?} did no work"
    );
}

#[test]
fn every_workload_passes_against_a_correct_server() {
    for workload in [
        Workload::Immediate,
        Workload::Once,
        Workload::Fresh,
        Workload::Timer,
        Workload::Json,
        Workload::Cpu,
        Workload::Fanout,
    ] {
        passes(workload, 1);
    }
}

#[test]
fn a_mix_with_streams_and_cancelled_requests_passes_and_cancels() {
    let report = run(Fault::None, Workload::Mixed, 3);
    assert_eq!(report.failures(), 0, "{:?}", report.first_details);
    assert!(report.cancelled > 0 && report.events > 0);
    assert_eq!(report.server_live_after, Some(0));
}

#[test]
fn long_lived_subscriptions_pass() {
    passes(Workload::Events, 1);
}

fn detected(fault: Fault, workload: Workload, class: &str) {
    let report = run(fault, workload, 2);
    assert!(
        report.class_count(class) > 0,
        "{fault:?} on {workload:?} was not detected as {class}: {:?} {:?}",
        report.classes,
        report.first_details
    );
}

#[test]
fn a_wrong_status_is_detected() {
    detected(Fault::Status, Workload::Immediate, "status");
}

#[test]
fn wrong_content_is_detected_in_each_kind_of_work() {
    for workload in [
        Workload::Json,
        Workload::Cpu,
        Workload::Fanout,
        Workload::Timer,
    ] {
        detected(Fault::Content, workload, "content");
    }
}

#[test]
fn a_stream_that_ends_early_is_detected() {
    detected(Fault::StreamEndsEarly, Workload::Mixed, "stream");
}

#[test]
fn events_out_of_order_are_detected() {
    detected(Fault::StreamSkips, Workload::Mixed, "stream");
}

#[test]
fn a_server_that_is_not_there_is_classified_by_its_error() {
    let runtime = Runtime::multi_thread(2).expect("a runtime");
    let handle = runtime.handle();
    let report = runtime.block_on(async {
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).expect("a port");
        let addr = listener.local_addr().expect("an address");
        drop(listener);
        drive(
            handle,
            addr,
            Workload::Immediate,
            4,
            1,
            Duration::ZERO,
            Duration::ZERO,
        )
        .await
    });
    assert!(report.failures() > 0 && report.operations == 0);
    assert!(
        report
            .classes
            .keys()
            .any(|class| class.starts_with("connect/")),
        "{:?}",
        report.classes
    );
    assert_eq!(report.server_live_after, None);
}

#[test]
fn timers_run_and_report_lateness() {
    let runtime = Runtime::multi_thread(4).expect("a runtime");
    let handle = runtime.handle();
    for expiry in [
        turul_rt_concurrency::Expiry::Together,
        turul_rt_concurrency::Expiry::Random,
    ] {
        let report = runtime.block_on(turul_rt_concurrency::timer_only(
            handle.clone(),
            50,
            2,
            expiry,
        ));
        assert!(report.sleeps > 0, "{expiry:?} slept never");
        assert!(report.late_p99 < 1_000_000, "{expiry:?} woke a second late");
    }
}

#[test]
fn a_server_without_deadlines_serves_alike() {
    let runtime = Runtime::multi_thread(4).expect("a runtime");
    let handle = runtime.handle();
    let report = runtime.block_on(async {
        let (server, _) = start(&handle, Fault::None, false).await.expect("a server");
        let report = drive(
            handle.clone(),
            server.local_addr(),
            Workload::Timer,
            4,
            1,
            Duration::ZERO,
            Duration::ZERO,
        )
        .await;
        server.shutdown(Duration::from_secs(5)).await;
        report
    });
    assert_eq!(report.failures(), 0, "{:?}", report.first_details);
}
