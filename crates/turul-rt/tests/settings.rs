//! What a runtime says it runs with, which is what the evidence of a measurement records.
// The backends whose settings are checked here are native-target ones, and a build may have neither.
#![cfg(all(
    any(feature = "native", feature = "tokio"),
    not(target_arch = "wasm32")
))]

use turul_rt::Runtime;

fn assert_settings(runtime: &Runtime, expected: &[(&str, &str)]) {
    let settings = runtime.settings();
    for (name, value) in expected {
        let found = settings.iter().find(|(key, _)| key == name);
        assert_eq!(
            found.map(|(_, value)| value.as_str()),
            Some(*value),
            "{name} in {settings:?}"
        );
    }
    // A row of measurements holds them in one field, the pairs apart by `;`.
    for (name, value) in &settings {
        for text in [*name, value.as_str()] {
            assert!(
                !text.is_empty() && !text.contains([' ', '\t', '\n', ';']),
                "{name}={value:?}"
            );
        }
    }
}

#[cfg(feature = "native")]
#[test]
fn a_native_runtime_says_what_its_profile_holds() {
    let runtime = Runtime::builder()
        .backend("native")
        .profile("io-responsive")
        .worker_threads(4)
        .build()
        .expect("a runtime");
    assert_settings(
        &runtime,
        &[
            ("backend", "native"),
            ("workers", "4"),
            ("scheduler", "worker-local-slots"),
            ("driver", "mio-few"),
            ("turn", "tasks:7"),
            ("next_task_slot", "shared"),
            ("next_task_newest", "no"),
            ("busy_events", "32"),
            ("compute_workers", "0"),
            ("control_workers", "0"),
            ("reserved_tasks", "none"),
        ],
    );
}

#[cfg(feature = "native")]
#[test]
fn a_setting_made_beside_a_profile_is_the_one_shown() {
    let runtime = Runtime::builder()
        .backend("native")
        .profile("balanced")
        .worker_threads(2)
        .next_task_slot("private")
        .next_task_newest(true)
        .compute_workers(1)
        .max_blocking_threads(8)
        .max_reserved_tasks(16)
        .build()
        .expect("a runtime");
    assert_settings(
        &runtime,
        &[
            ("scheduler", "worker-local-handoff"),
            ("turn", "adaptive:1000"),
            ("next_task_slot", "private"),
            ("next_task_newest", "yes"),
            ("busy_events", "none"),
            ("compute_workers", "1"),
            ("blocking_threads", "8"),
            ("reserved_tasks", "16"),
        ],
    );
}

#[cfg(feature = "tokio")]
#[test]
fn a_tokio_runtime_says_what_it_was_tuned_to() {
    let runtime = Runtime::builder()
        .backend("tokio")
        .worker_threads(2)
        .tokio_event_interval(7)
        .tokio_lifo_slot(true)
        .build()
        .expect("a runtime");
    assert_settings(
        &runtime,
        &[
            ("backend", "tokio"),
            ("workers", "2"),
            ("event_interval", "7"),
            ("lifo_slot", "yes"),
        ],
    );
}

// The variable is set on a process of its own: a test cannot set one for itself.
#[cfg(feature = "tokio")]
#[test]
fn a_tokio_variable_is_read_by_every_build() {
    const VARIABLE: &str = "TURUL_RT_TOKIO_EVENT_INTERVAL";
    if std::env::var_os(VARIABLE).is_some() {
        let runtime = Runtime::builder()
            .backend("tokio")
            .build()
            .expect("a tokio runtime");
        assert_settings(&runtime, &[("event_interval", "7")]);
        return;
    }
    let child = std::process::Command::new(std::env::current_exe().expect("this test"))
        .args(["--exact", "a_tokio_variable_is_read_by_every_build"])
        .env(VARIABLE, "7")
        .output()
        .expect("a child process");
    let said = String::from_utf8_lossy(&child.stdout);
    assert!(
        child.status.success() && said.contains("1 passed"),
        "{said}"
    );
}

#[cfg(all(feature = "native", feature = "tokio"))]
#[test]
fn a_backend_named_in_code_wins_over_the_variable() {
    const VARIABLE: &str = turul_rt::BACKEND;
    if std::env::var_os(VARIABLE).is_some_and(|name| name == "tokio") {
        let named = Runtime::builder().backend("native").build();
        assert_eq!(named.expect("a native runtime").backend(), "native");
        let unnamed = Runtime::builder().build();
        assert_eq!(unnamed.expect("a tokio runtime").backend(), "tokio");
        return;
    }
    let child = std::process::Command::new(std::env::current_exe().expect("this test"))
        .args(["--exact", "a_backend_named_in_code_wins_over_the_variable"])
        .env(VARIABLE, "tokio")
        .output()
        .expect("a child process");
    let said = String::from_utf8_lossy(&child.stdout);
    assert!(
        child.status.success() && said.contains("1 passed"),
        "{said}"
    );
}
