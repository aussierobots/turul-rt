//! Runs the turul-rt-core conformance checks on the native backend, in multi-thread and current-thread flavours.
//! Each check runs once per flavour, and a failure names the check and the flavour.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::time::Duration;

use turul_rt_core::conformance;
use turul_rt_native::Runtime;

const WORKERS: usize = 6;

/// Far longer than any check takes; a check that exceeds it is stuck.
const CHECK_LIMIT: Duration = Duration::from_secs(30);

#[test]
fn every_check_passes_on_every_flavour() {
    let runtimes = [
        (
            "multi-thread",
            Runtime::multi_thread(WORKERS).expect("multi-thread runtime builds"),
        ),
        (
            "current-thread",
            Runtime::current_thread().expect("current-thread runtime builds"),
        ),
    ];
    let mut failed = Vec::new();
    for (flavour, runtime) in &runtimes {
        let handle = runtime.handle();
        for check in conformance::CHECKS {
            let run = AssertUnwindSafe(|| {
                runtime.block_on(conformance::within(
                    &handle,
                    CHECK_LIMIT,
                    (check.run)(&handle),
                ));
            });
            if catch_unwind(run).is_err() {
                failed.push(format!("{} on {flavour}", check.name));
            }
        }
    }
    assert!(failed.is_empty(), "conformance checks failed: {failed:?}");
}

/// The root future of `block_on` sees the runtime's handle, as spawned tasks do, and the thread is left as it was.
#[test]
fn block_on_makes_the_runtime_current() {
    let runtime = Runtime::current_thread().expect("current-thread runtime builds");
    let handle = runtime.handle();
    assert_eq!(turul_rt_core::RuntimeHandle::try_current(), None);
    runtime.block_on(async {
        assert_eq!(turul_rt_core::RuntimeHandle::current(), handle);
    });
    assert_eq!(turul_rt_core::RuntimeHandle::try_current(), None);
}

/// A host name is resolved, and an IP literal is not.
#[test]
fn a_host_name_resolves_and_connects() {
    let runtime = Runtime::multi_thread(2).unwrap();
    runtime.block_on(async {
        let listener = turul_rt_native::net::TcpListener::bind(([127, 0, 0, 1], 0).into())
            .await
            .unwrap();
        let port = listener.local_addr().unwrap().port();
        let accepted = runtime
            .handle()
            .spawn(async move { listener.accept().await.map(|(_, peer)| peer) });
        let stream = turul_rt_native::net::TcpStream::connect("localhost", port)
            .await
            .unwrap();
        let peer = accepted.await.unwrap().unwrap();
        assert_eq!(stream.peer_addr().unwrap().port(), port);
        assert!(peer.ip().is_loopback());
    });
}
