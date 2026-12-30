//! Every name of both preludes, imported by name, so that each backend feature set has to offer all of them.

#![allow(unused_imports)]

use turul_rt::prelude::{
    BoxFuture, CancellationToken, Duration, Elapsed, Instant, JoinError, JoinHandle, MaybeSend,
    MaybeSync, Net, Runtime, RuntimeHandle, ScopeHandle, SystemTime, TaskScope, TcpListener,
    TcpStream, mpsc, sleep, sleep_until, spawn, spawn_blocking, timeout,
};

#[test]
fn the_contract_prelude_is_the_same_names_without_the_facade_s_own() {
    use turul_rt_core::prelude::{
        BoxFuture, CancellationToken, Duration, Elapsed, Instant, JoinError, JoinHandle, MaybeSend,
        MaybeSync, RuntimeHandle, ScopeHandle, SystemTime, TaskScope, mpsc,
    };
}
