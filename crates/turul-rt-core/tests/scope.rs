//! `TaskScope`: ownership, cancellation, nesting and drop, on a backend the test drives by hand.

mod common;

use std::future::pending;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::task::Poll;

use common::{Manual, poll_join};
use turul_rt_core::{JoinError, RuntimeHandle};

fn handle() -> (RuntimeHandle, Manual) {
    let backend = Manual::default();
    (RuntimeHandle::new(backend.clone()), backend)
}

/// Sets a flag when dropped, to show a task's future was dropped.
struct Flag(Arc<AtomicBool>);

impl Drop for Flag {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

#[test]
fn a_scope_task_returns_its_output() {
    let (handle, backend) = handle();
    let scope = handle.scope();
    let mut task = scope.spawn(async { 41 + 1 });
    backend.run();
    assert!(matches!(poll_join(&mut task), Poll::Ready(Ok(42))));
}

#[test]
fn cancelling_a_scope_cancels_its_pending_tasks_and_drops_their_futures() {
    let (handle, backend) = handle();
    let scope = handle.scope();
    let dropped = Arc::new(AtomicBool::new(false));
    let flag = Flag(Arc::clone(&dropped));
    let mut task = scope.spawn(async move {
        let _flag = flag;
        pending::<()>().await;
    });
    backend.run();
    assert!(!dropped.load(Ordering::SeqCst));
    scope.cancel();
    backend.run();
    assert!(dropped.load(Ordering::SeqCst), "the future was not dropped");
    assert!(matches!(poll_join(&mut task), Poll::Ready(Err(e)) if e.is_cancelled()));
}

#[test]
fn cancelling_a_scope_leaves_a_finished_task_with_its_output() {
    let (handle, backend) = handle();
    let scope = handle.scope();
    let mut task = scope.spawn(async { "done" });
    backend.run();
    scope.cancel();
    assert!(matches!(poll_join(&mut task), Poll::Ready(Ok("done"))));
}

#[test]
fn dropping_a_scope_cancels_its_tasks() {
    let (handle, backend) = handle();
    let scope = handle.scope();
    let mut task = scope.spawn(pending::<()>());
    backend.run();
    drop(scope);
    backend.run();
    assert!(matches!(poll_join(&mut task), Poll::Ready(Err(e)) if e.is_cancelled()));
}

#[test]
fn a_task_spawned_into_a_cancelled_scope_is_never_polled() {
    let (handle, backend) = handle();
    let scope = handle.scope();
    scope.cancel();
    let polled = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&polled);
    let mut task = scope.spawn(async move {
        counter.fetch_add(1, Ordering::SeqCst);
    });
    backend.run();
    assert_eq!(polled.load(Ordering::SeqCst), 0);
    assert!(matches!(poll_join(&mut task), Poll::Ready(Err(e)) if e.is_cancelled()));
}

#[test]
fn cancelling_a_scope_cancels_its_children_but_not_the_other_way_round() {
    let (handle, backend) = handle();
    let parent = handle.scope();
    let child = parent.child();
    let mut parent_task = parent.spawn(pending::<()>());
    let mut child_task = child.spawn(pending::<()>());
    backend.run();

    child.cancel();
    backend.run();
    assert!(matches!(poll_join(&mut child_task), Poll::Ready(Err(e)) if e.is_cancelled()));
    assert!(
        poll_join(&mut parent_task).is_pending(),
        "a child's cancel reached its parent"
    );

    let grandchild = child.child();
    let mut grandchild_task = grandchild.spawn(pending::<()>());
    parent.cancel();
    backend.run();
    assert!(matches!(poll_join(&mut parent_task), Poll::Ready(Err(e)) if e.is_cancelled()));
    assert!(matches!(poll_join(&mut grandchild_task), Poll::Ready(Err(e)) if e.is_cancelled()));
}

#[test]
fn a_panic_in_a_scope_task_is_reported_as_a_panic() {
    let (handle, backend) = handle();
    let scope = handle.scope();
    let mut task = scope.spawn(async { panic!("expected: scope task") });
    backend.run();
    let Poll::Ready(Err(error)) = poll_join(&mut task) else {
        panic!("the task did not end in an error");
    };
    assert!(error.is_panic());
}

#[test]
fn a_scope_cancelled_task_reports_cancelled_not_panicked() {
    let (handle, backend) = handle();
    let scope = handle.scope();
    let mut task = scope.spawn(pending::<()>());
    backend.run();
    scope.cancel();
    backend.run();
    let Poll::Ready(Err(error)) = poll_join(&mut task) else {
        panic!("the task did not end in an error");
    };
    assert!(matches!(error, JoinError::Cancelled));
}

/// A destructor that panics as a cancel destroys the future is discarded, as it is for an abort: the task had ended.
#[test]
fn a_destructor_that_panics_as_a_scope_cancels_is_discarded() {
    struct Panics;
    impl Drop for Panics {
        fn drop(&mut self) {
            panic!("expected: a destructor that panics");
        }
    }
    for by_abort in [true, false] {
        let (handle, backend) = handle();
        let scope = handle.scope();
        let guard = Panics;
        let mut task = scope.spawn(async move {
            let _guard = guard;
            pending::<()>().await;
        });
        backend.run();
        if by_abort {
            task.abort();
        } else {
            scope.cancel();
        }
        backend.run();
        assert!(
            matches!(poll_join(&mut task), Poll::Ready(Err(JoinError::Cancelled))),
            "by abort: {by_abort}"
        );
    }
}

#[test]
fn a_scope_handle_spawns_on_the_scope_without_owning_it() {
    let (handle, backend) = handle();
    let scope = handle.scope();
    let scope_handle = scope.handle();
    let mut task = scope_handle.spawn(pending::<()>());
    drop(scope_handle.clone());
    backend.run();
    assert!(!scope_handle.is_cancelled());
    assert!(poll_join(&mut task).is_pending());

    drop(scope);
    assert!(scope_handle.is_cancelled());
    backend.run();
    assert!(matches!(
        poll_join(&mut task),
        Poll::Ready(Err(JoinError::Cancelled))
    ));

    let mut late = scope_handle.spawn(async { 1 });
    backend.run();
    assert!(matches!(
        poll_join(&mut late),
        Poll::Ready(Err(JoinError::Cancelled))
    ));
}
