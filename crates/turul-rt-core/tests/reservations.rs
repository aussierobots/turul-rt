//! Places for reserved work: taken or refused at once, and held until the future that holds one is destroyed.

mod common;

use std::future::pending;
use std::task::Poll;

use common::{Manual, poll_join};
use turul_rt_core::{Reservation, RuntimeHandle};

/// A handle that allows `max` places, on a backend the test drives.
fn limited(max: usize) -> (RuntimeHandle, Manual) {
    let backend = Manual::default();
    let handle = RuntimeHandle::new(backend.clone());
    assert!(handle.limit_reservations(max));
    (handle, backend)
}

/// Takes the only place of `handle`, which must be free.
fn the_place(handle: &RuntimeHandle) -> Reservation {
    handle.try_reserve().expect("the place is free")
}

fn is_free(handle: &RuntimeHandle) -> bool {
    handle.try_reserve().is_ok()
}

#[test]
fn an_unset_limit_refuses_nothing() {
    let handle = RuntimeHandle::new(Manual::default());
    let held: Vec<_> = (0..1000).map(|_| handle.try_reserve()).collect();
    assert!(held.iter().all(Result::is_ok));
}

#[test]
fn a_full_limit_refuses_at_once_until_a_place_is_freed() {
    let (handle, _backend) = limited(2);
    let first = the_place(&handle);
    let _second = the_place(&handle);
    let refused = handle.try_reserve().expect_err("both places are taken");
    assert_eq!(refused.to_string(), "all 2 places are reserved");
    drop(first);
    assert!(is_free(&handle));
}

#[test]
fn a_limit_is_set_once() {
    let (handle, _backend) = limited(1);
    assert!(!handle.limit_reservations(5), "a second limit was taken");
    let _held = the_place(&handle);
    assert!(!is_free(&handle), "the limit changed");
}

#[test]
fn clones_and_the_current_handle_count_the_same_places() {
    let (handle, backend) = limited(1);
    let _held = the_place(&handle.clone());
    assert!(!is_free(&handle));
    let mut task = handle.spawn(async { is_free(&RuntimeHandle::current()) });
    backend.run();
    assert!(matches!(poll_join(&mut task), Poll::Ready(Ok(false))));
}

#[test]
fn spawn_is_neither_counted_nor_refused() {
    let (handle, backend) = limited(1);
    let held = the_place(&handle);
    let mut task = handle.spawn(async { 7 });
    backend.run();
    assert!(matches!(poll_join(&mut task), Poll::Ready(Ok(7))));
    drop(held);
    drop(handle.spawn(pending::<()>()));
    backend.run();
    assert!(is_free(&handle), "a spawned task took a place");
}

#[test]
fn a_place_is_free_once_the_work_that_holds_it_completes() {
    let (handle, backend) = limited(1);
    let mut task = handle.spawn(the_place(&handle).hold(async { 3 }));
    assert!(!is_free(&handle));
    backend.run();
    assert!(is_free(&handle), "completion kept the place");
    assert!(matches!(poll_join(&mut task), Poll::Ready(Ok(3))));
}

#[test]
fn an_aborted_task_frees_its_place_before_it_is_reported() {
    let (handle, backend) = limited(1);
    let mut task = handle.spawn(the_place(&handle).hold(pending::<()>()));
    backend.run();
    assert!(!is_free(&handle), "a waiting task let go of its place");
    task.abort();
    assert!(
        !is_free(&handle),
        "the place was freed before the task ended"
    );
    backend.run();
    assert!(is_free(&handle));
    assert!(matches!(poll_join(&mut task), Poll::Ready(Err(_))));
}

#[test]
fn a_task_its_scope_cancels_frees_its_place() {
    let (handle, backend) = limited(1);
    let scope = handle.scope();
    drop(scope.spawn(the_place(&handle).hold(pending::<()>())));
    backend.run();
    assert!(!is_free(&handle));
    drop(scope);
    backend.run();
    assert!(is_free(&handle));
}

#[test]
fn a_task_dropped_by_its_backend_frees_its_place_started_or_not() {
    let (handle, backend) = limited(1);
    drop(handle.spawn(the_place(&handle).hold(pending::<()>())));
    drop(backend.take_tasks());
    assert!(is_free(&handle), "a task that never ran kept its place");
    drop(handle.spawn(the_place(&handle).hold(pending::<()>())));
    backend.run();
    drop(backend.take_tasks());
    assert!(is_free(&handle), "a waiting task kept its place");
}

#[test]
fn a_task_that_panics_frees_its_place() {
    let (handle, backend) = limited(1);
    let mut task = handle.spawn(the_place(&handle).hold(async { panic!("expected") }));
    backend.run();
    assert!(is_free(&handle));
    assert!(matches!(poll_join::<()>(&mut task), Poll::Ready(Err(error)) if error.is_panic()));
}

/// Says when it is dropped whether a place was free, and panics if told to.
struct Destructor {
    handle: RuntimeHandle,
    found_free: std::sync::mpsc::Sender<bool>,
    panics: bool,
}

impl Drop for Destructor {
    fn drop(&mut self) {
        let _ = self.found_free.send(is_free(&self.handle));
        assert!(!self.panics, "expected");
    }
}

#[test]
fn the_work_is_destroyed_before_its_place_is_free() {
    for panics in [false, true] {
        let (handle, backend) = limited(1);
        let (found_free, found) = std::sync::mpsc::channel();
        let destructor = Destructor {
            handle: handle.clone(),
            found_free,
            panics,
        };
        let task = handle.spawn(the_place(&handle).hold(async move {
            let _destructor = destructor;
            pending::<()>().await;
        }));
        backend.run();
        task.abort();
        backend.run();
        assert_eq!(found.try_recv(), Ok(false), "panics: {panics}");
        assert!(is_free(&handle), "panics: {panics}");
    }
}

#[test]
fn a_scopes_places_are_its_own() {
    let (handle, _backend) = limited(1);
    let scope = handle.scope().max_reserved_tasks(1);
    let child = scope.child();
    let _runtimes = the_place(&handle);
    let _scopes = scope.try_reserve().expect("not the runtime's place");
    assert!(scope.try_reserve().is_err());
    assert!(scope.handle().try_reserve().is_err());
    let _childs = child.try_reserve().expect("not the parent's place");
}
