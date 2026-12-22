//! `MaybeSend`, `MaybeSync` and `BoxFuture` on a native target, where they mean `Send` and `Sync`.
#![cfg(not(target_family = "wasm"))]

use std::rc::Rc;

use turul_rt_core::{BoxFuture, MaybeSend, MaybeSync};

fn requires_maybe_send<T: MaybeSend + ?Sized>() {}
fn requires_maybe_sync<T: MaybeSync + ?Sized>() {}
fn boxed_is_send(future: BoxFuture<'static, u8>) -> impl Send {
    future
}

#[test]
fn send_and_sync_types_satisfy_the_markers() {
    requires_maybe_send::<u8>();
    requires_maybe_send::<String>();
    requires_maybe_send::<dyn Fn() + Send>();
    requires_maybe_sync::<u8>();
    requires_maybe_sync::<std::sync::Mutex<u8>>();
}

#[test]
fn a_boxed_future_is_send_on_native_targets() {
    let future: BoxFuture<'static, u8> = Box::pin(async { 1 });
    let _ = boxed_is_send(future);
}

#[test]
fn a_type_that_is_not_send_does_not_satisfy_the_marker() {
    trait AmbiguousIfMaybeSend<A> {
        fn check() {}
    }
    impl<T: ?Sized> AmbiguousIfMaybeSend<()> for T {}
    impl<T: ?Sized + MaybeSend> AmbiguousIfMaybeSend<u8> for T {}
    // Does not compile if `Rc<u8>` is `MaybeSend`: the call is then ambiguous.
    <Rc<u8> as AmbiguousIfMaybeSend<_>>::check();
}
