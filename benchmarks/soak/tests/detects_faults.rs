//! The soak's checks, tested: a clean run passes, and every way the server or the load can go wrong fails a run.

use std::time::Duration;

use turul_rt_soak::{Counters, Fault, Totals, failures, join_load, run};

fn soak(fault: Fault) -> Totals {
    run(
        Duration::from_secs(3),
        Duration::from_millis(300),
        fault,
        false,
    )
}

fn passing() -> Totals {
    Totals {
        requests: 1,
        events_read: 1,
        streams_opened: 1,
        disconnects: 1,
        errors: 0,
        connect_errors: 0,
        live_handlers: 0,
        rss_kib: vec![100, 100, 100, 100, 100],
        rss_unreadable: 0,
        judge_growth: true,
        first_errors: Vec::new(),
    }
}

#[test]
fn a_clean_run_passes() {
    let totals = soak(Fault::None);
    assert!(
        failures(&totals).is_empty(),
        "a clean run failed: {:?}",
        failures(&totals)
    );
}

fn detected(fault: Fault) {
    let totals = soak(fault);
    assert!(
        totals.errors > 0 && !failures(&totals).is_empty(),
        "{fault:?} was not detected: {:?}",
        failures(&totals)
    );
}

#[test]
fn a_wrong_status_is_detected() {
    detected(Fault::WrongStatus);
}

#[test]
fn a_wrong_body_is_detected() {
    detected(Fault::WrongBody);
}

#[test]
fn a_short_echo_is_detected() {
    detected(Fault::ShortEcho);
}

#[test]
fn a_stream_that_ends_early_is_detected() {
    detected(Fault::StreamEnds);
}

#[test]
fn events_out_of_order_are_detected() {
    detected(Fault::StreamOutOfOrder);
}

#[test]
fn a_stream_body_that_fails_is_detected() {
    detected(Fault::StreamBodyFails);
}

#[test]
fn a_load_task_that_panics_fails_the_run() {
    let runtime = turul_rt_soak::runtime();
    let handle = runtime.handle();
    let counters = Counters::default();
    runtime.block_on(async {
        let tasks = vec![handle.spawn(async { panic!("the load failed on purpose") })];
        join_load(tasks, &counters).await;
    });
    assert_eq!(counters.errors(), 1);
}

#[test]
fn connects_that_fail_in_the_disconnect_load_are_counted() {
    let totals = turul_rt_soak::run_disconnects_against_nothing(Duration::from_millis(500));
    assert!(totals > 0, "failed connects were ignored");
}

#[test]
fn memory_that_could_not_be_read_fails_the_run() {
    let mut totals = passing();
    assert!(failures(&totals).is_empty());
    totals.rss_unreadable = 1;
    assert!(!failures(&totals).is_empty());
    totals.rss_unreadable = 0;
    totals.rss_kib = Vec::new();
    assert!(!failures(&totals).is_empty(), "no readings passed");
}

#[test]
fn memory_growth_and_missing_load_fail_the_run() {
    let mut totals = passing();
    totals.rss_kib = vec![100, 100, 100, 100, 300];
    assert!(!failures(&totals).is_empty());
    let mut totals = passing();
    totals.events_read = 0;
    assert!(
        !failures(&totals).is_empty(),
        "load that did not run passed"
    );
    let mut totals = passing();
    totals.live_handlers = 1;
    assert!(!failures(&totals).is_empty());
}
