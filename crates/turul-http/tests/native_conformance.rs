//! The transport conformance checks over the native backend's sockets, on both runtime flavours.

use std::panic::{AssertUnwindSafe, catch_unwind};

use turul_http::conformance::{CHECKS, NativeTransport, within};
use turul_rt_native::Runtime;

#[test]
fn every_check_passes_on_every_flavour() {
    let runtimes = [
        (
            "multi-thread",
            Runtime::multi_thread(4).expect("multi-thread runtime builds"),
        ),
        (
            "current-thread",
            Runtime::current_thread().expect("current-thread runtime builds"),
        ),
    ];
    let mut failed = Vec::new();
    for (flavour, runtime) in &runtimes {
        let transport = NativeTransport::new(runtime.handle());
        for check in CHECKS {
            let run =
                AssertUnwindSafe(|| runtime.block_on(within(&transport, (check.run)(&transport))));
            if catch_unwind(run).is_err() {
                failed.push(format!("{} on {flavour}", check.name));
            }
        }
    }
    assert!(failed.is_empty(), "transport checks failed: {failed:?}");
}
