//! The task wrapper's behaviour, on a backend the test drives by hand: the current handle, abort, panics, shutdown and
//! wake-ups.

mod common;

use std::future::{Future, pending, poll_fn};
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll, Waker};

use common::{Manual, Wakes, poll_join};
use turul_rt_core::{JoinError, RuntimeHandle};

/// Panics unless the poll is `Ready(Err(Cancelled))`.
fn assert_cancelled<T>(poll: Poll<Result<T, JoinError>>) {
    assert!(matches!(poll, Poll::Ready(Err(error)) if error.is_cancelled()));
}

fn handle() -> (RuntimeHandle, Manual) {
    let backend = Manual::default();
    (RuntimeHandle::new(backend.clone()), backend)
}

#[test]
fn a_task_sees_the_handle_that_spawned_it_and_the_thread_is_restored_after() {
    let (outer, outer_backend) = handle();
    let (inner, inner_backend) = handle();
    assert_eq!(RuntimeHandle::try_current(), None);

    let mut outer_task = outer.spawn({
        let (outer, inner) = (outer.clone(), inner.clone());
        async move {
            assert_eq!(RuntimeHandle::current(), outer);
            // A task polled inside this poll installs its own handle, and this poll's handle returns after it.
            let nested = inner.spawn(async { RuntimeHandle::current() });
            inner_backend.run();
            assert_eq!(RuntimeHandle::current(), outer);
            Some(nested)
        }
    });
    outer_backend.run();
    let Poll::Ready(Ok(Some(mut nested_task))) = poll_join(&mut outer_task) else {
        panic!("the outer task did not finish");
    };
    let Poll::Ready(Ok(seen)) = poll_join(&mut nested_task) else {
        panic!("the nested task did not finish");
    };
    assert_eq!(seen, inner);
    assert_eq!(RuntimeHandle::try_current(), None);
}

#[test]
fn a_panicking_task_leaves_the_current_handle_as_it_found_it() {
    let (outer, outer_backend) = handle();
    let (inner, inner_backend) = handle();

    let mut survivor = outer.spawn({
        let (outer, inner) = (outer.clone(), inner.clone());
        async move {
            let mut doomed = inner.spawn(async { panic!("expected: the wrapper catches this") });
            inner_backend.run();
            assert!(matches!(poll_join(&mut doomed), Poll::Ready(Err(error)) if error.is_panic()));
            assert_eq!(RuntimeHandle::current(), outer);
        }
    });
    outer_backend.run();
    assert!(matches!(poll_join(&mut survivor), Poll::Ready(Ok(()))));
    assert_eq!(RuntimeHandle::try_current(), None);
}

#[test]
fn enter_makes_a_handle_current_until_the_guard_drops() {
    let (outer, _) = handle();
    let (inner, _) = handle();
    {
        let _outer = outer.enter();
        assert_eq!(RuntimeHandle::current(), outer);
        {
            let _inner = inner.enter();
            assert_eq!(RuntimeHandle::current(), inner);
        }
        assert_eq!(RuntimeHandle::current(), outer);
    }
    assert_eq!(RuntimeHandle::try_current(), None);
}

#[test]
#[should_panic(expected = "no turul-rt runtime")]
fn current_panics_with_no_task_and_no_default() {
    let _ = RuntimeHandle::current();
}

#[test]
fn abort_before_the_first_poll_drops_the_future_unpolled() {
    let (handle, backend) = handle();
    let polled = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let flag = Arc::clone(&polled);
    let mut task =
        handle.spawn(async move { flag.store(true, std::sync::atomic::Ordering::SeqCst) });
    task.abort();
    backend.run();
    assert_cancelled(poll_join(&mut task));
    assert!(!polled.load(std::sync::atomic::Ordering::SeqCst));
}

#[test]
fn abort_wakes_a_parked_task_and_it_is_dropped_at_its_next_poll() {
    let (handle, backend) = handle();
    let mut task = handle.spawn(pending::<()>());
    backend.run();
    assert!(poll_join(&mut task).is_pending());
    let before = backend.wakes();
    task.abort();
    assert_eq!(backend.wakes(), before + 1, "abort did not wake the task");
    backend.run();
    assert_cancelled(poll_join(&mut task));
}

#[test]
fn aborting_a_finished_task_does_nothing_and_its_output_is_still_returned() {
    let (handle, backend) = handle();
    let mut task = handle.spawn(async { 5u8 });
    backend.run();
    assert!(task.is_finished());
    task.abort();
    task.abort();
    assert!(matches!(poll_join(&mut task), Poll::Ready(Ok(5))));
}

#[test]
fn a_task_dropped_by_its_backend_reports_cancelled() {
    let (handle, backend) = handle();
    let mut task = handle.spawn(pending::<()>());
    backend.run();
    assert!(!task.is_finished());
    backend.drop_tasks();
    assert!(task.is_finished());
    assert_cancelled(poll_join(&mut task));
}

#[test]
fn finishing_wakes_the_task_awaiting_the_handle_once() {
    let (handle, backend) = handle();
    let task = handle.spawn(async { "done" });
    let joiner = Arc::new(common::Wakes::default());
    let waker = Waker::from(Arc::clone(&joiner));
    let mut task = task;
    assert!(
        Pin::new(&mut task)
            .poll(&mut Context::from_waker(&waker))
            .is_pending()
    );
    backend.run();
    assert_eq!(joiner.count(), 1);
    assert!(matches!(poll_join(&mut task), Poll::Ready(Ok("done"))));
}

#[test]
fn a_dropped_handle_detaches_the_task_and_discards_its_output() {
    let (handle, backend) = handle();
    let ran = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let flag = Arc::clone(&ran);
    drop(handle.spawn(async move {
        poll_fn(|_| Poll::Ready(())).await;
        flag.store(true, std::sync::atomic::Ordering::SeqCst);
        vec![1u8; 4]
    }));
    backend.run();
    assert!(ran.load(std::sync::atomic::Ordering::SeqCst));
}

#[test]
fn a_captured_panic_can_be_resumed_with_its_payload() {
    let (handle, backend) = handle();
    // A formatted message with a run-time value is a `String` payload; a literal would be a `&str`.
    let number = std::hint::black_box(7);
    let mut task = handle.spawn(async move { panic!("expected: boom {number}") });
    backend.run();
    let Poll::Ready(Err(error)) = poll_join(&mut task) else {
        panic!("the task did not panic");
    };
    assert!(error.is_panic() && !error.is_cancelled());
    let payload = error.into_panic();
    let raised = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        std::panic::resume_unwind(payload)
    }))
    .expect_err("resume_unwind raises the captured panic again");
    assert_eq!(
        raised.downcast_ref::<String>().map(String::as_str),
        Some("expected: boom 7")
    );
}

#[test]
#[should_panic(expected = "called on a cancelled task")]
fn into_panic_on_a_cancelled_error_panics() {
    let _ = JoinError::Cancelled.into_panic();
}

/// Records what `RuntimeHandle::try_current` returns while it is dropped.
struct SeesHandleOnDrop(Arc<std::sync::Mutex<Option<Option<RuntimeHandle>>>>);

impl Drop for SeesHandleOnDrop {
    fn drop(&mut self) {
        *self.0.lock().unwrap() = Some(RuntimeHandle::try_current());
    }
}

#[test]
fn an_aborted_task_is_dropped_with_its_handle_current() {
    let (handle, backend) = handle();
    let seen = Arc::default();
    let guard = SeesHandleOnDrop(Arc::clone(&seen));
    let task = handle.spawn(async move {
        let _guard = guard;
        pending::<()>().await;
    });
    backend.run();
    task.abort();
    backend.run();
    assert_eq!(*seen.lock().unwrap(), Some(Some(handle)));
}

#[test]
fn a_task_dropped_by_its_backend_is_dropped_with_its_handle_current() {
    let (handle, backend) = handle();
    let seen = Arc::default();
    let guard = SeesHandleOnDrop(Arc::clone(&seen));
    let _task = handle.spawn(async move {
        let _guard = guard;
        pending::<()>().await;
    });
    backend.run();
    backend.drop_tasks();
    assert_eq!(*seen.lock().unwrap(), Some(Some(handle)));
}

struct PanicsOnDrop;

impl Drop for PanicsOnDrop {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            panic!("expected: a destructor panicked");
        }
    }
}

#[test]
fn a_destructor_that_panics_on_abort_does_not_escape_the_backend() {
    let (handle, backend) = handle();
    let mut task = handle.spawn(async {
        let _guard = PanicsOnDrop;
        pending::<()>().await;
    });
    backend.run();
    task.abort();
    backend.run();
    assert_cancelled(poll_join(&mut task));
}

#[test]
fn an_enter_guard_stays_on_its_thread() {
    trait AmbiguousIfSend<A> {
        fn check() {}
    }
    impl<T: ?Sized> AmbiguousIfSend<()> for T {}
    impl<T: ?Sized + Send> AmbiguousIfSend<u8> for T {}
    // Does not compile if `EnterGuard` is `Send`: the call is then ambiguous.
    <turul_rt_core::EnterGuard as AmbiguousIfSend<_>>::check();
}

#[test]
fn a_join_error_is_send_and_sync_and_converts_into_a_boxed_error() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<JoinError>();
    let boxed: Box<dyn std::error::Error + Send + Sync> = JoinError::Cancelled.into();
    assert_eq!(boxed.to_string(), "task cancelled");
}

#[test]
fn a_panic_payload_survives_the_conversion_to_a_shared_error() {
    let (handle, backend) = handle();
    let mut task = handle.spawn(async { panic!("expected: shared") });
    backend.run();
    let Poll::Ready(Err(error)) = poll_join(&mut task) else {
        panic!("the task did not panic");
    };
    // Sharing the error across threads does not lose what the task panicked with.
    let error = std::thread::scope(|scope| scope.spawn(move || error).join().unwrap());
    let payload = error.into_panic();
    assert_eq!(payload.downcast_ref::<&str>(), Some(&"expected: shared"));
}

#[test]
#[should_panic(expected = "polled after it returned its result")]
fn polling_a_join_handle_after_it_returned_panics() {
    let (handle, backend) = handle();
    let mut task = handle.spawn(async { 1 });
    backend.run();
    assert!(matches!(poll_join(&mut task), Poll::Ready(Ok(1))));
    let _ = poll_join(&mut task);
}

#[test]
fn dropping_a_join_handle_releases_its_waker() {
    let (handle, backend) = handle();
    let task = handle.spawn(pending::<()>());
    backend.run();
    let wakes = Arc::new(common::Wakes::default());
    let waker = Waker::from(Arc::clone(&wakes));
    let mut task = task;
    assert!(
        Pin::new(&mut task)
            .poll(&mut Context::from_waker(&waker))
            .is_pending()
    );
    assert_eq!(Arc::strong_count(&wakes), 3);
    drop(task);
    drop(waker);
    assert_eq!(Arc::strong_count(&wakes), 1, "the handle kept its waker");
    // The pending task holds its handle, which holds this backend, which holds the task: shutting the backend down
    // breaks the cycle, as a runtime does.
    backend.drop_tasks();
}

#[test]
fn a_task_polled_again_after_it_finished_is_ready_and_changes_nothing() {
    let (handle, backend) = handle();
    let mut join = handle.spawn(async { 3 });
    let mut task = backend.take_tasks().pop().expect("one task");
    let mut cx = Context::from_waker(Waker::noop());
    assert_eq!(task.as_mut().poll(&mut cx), Poll::Ready(()));
    assert_eq!(task.as_mut().poll(&mut cx), Poll::Ready(()));
    assert!(matches!(poll_join(&mut join), Poll::Ready(Ok(3))));
}

#[test]
fn a_join_error_prints_both_variants() {
    assert_eq!(format!("{:?}", JoinError::Cancelled), "Cancelled");
    assert_eq!(JoinError::Cancelled.to_string(), "task cancelled");
    let (handle, backend) = handle();
    let mut task = handle.spawn(async { panic!("expected: printed") });
    backend.run();
    let Poll::Ready(Err(error)) = poll_join(&mut task) else {
        panic!("the task did not panic");
    };
    assert_eq!(error.to_string(), "task panicked: expected: printed");
    assert_eq!(
        format!("{error:?}"),
        "Panicked(PanicPayload { message: Some(\"expected: printed\"), .. })"
    );
}

/// The error a task's panic produces, once the backend has run the task.
fn panic_error<F>(future: F) -> JoinError
where
    F: Future<Output = ()> + Send + 'static,
{
    let (handle, backend) = handle();
    let mut task = handle.spawn(future);
    backend.run();
    let Poll::Ready(Err(error)) = poll_join(&mut task) else {
        panic!("the task did not panic");
    };
    error
}

fn message_of(error: &JoinError) -> Option<&str> {
    match error {
        JoinError::Panicked(payload) => payload.message(),
        _ => panic!("the task did not panic"),
    }
}

#[test]
fn a_panic_with_a_str_message_is_readable_without_consuming_the_error() {
    let error = panic_error(async { panic!("expected: a literal") });
    assert_eq!(message_of(&error), Some("expected: a literal"));
    assert_eq!(error.to_string(), "task panicked: expected: a literal");
    // The payload is still there to re-raise.
    let payload = error.into_panic();
    assert_eq!(payload.downcast_ref::<&str>(), Some(&"expected: a literal"));
}

#[test]
fn a_panic_with_a_formatted_message_is_readable_without_consuming_the_error() {
    let number = 7;
    let error = panic_error(async move { panic!("expected: formatted {number}") });
    assert_eq!(message_of(&error), Some("expected: formatted 7"));
    assert_eq!(error.to_string(), "task panicked: expected: formatted 7");
    let payload = error.into_panic();
    assert_eq!(
        payload.downcast_ref::<String>().map(String::as_str),
        Some("expected: formatted 7")
    );
}

#[test]
fn a_panic_with_another_payload_has_no_message() {
    let error = panic_error(async { std::panic::panic_any(7_u32) });
    assert_eq!(message_of(&error), None);
    assert_eq!(error.to_string(), "task panicked");
    assert_eq!(
        format!("{error:?}"),
        "Panicked(PanicPayload { message: None, .. })"
    );
    assert_eq!(error.into_panic().downcast_ref::<u32>(), Some(&7));
}

/// The wrapper keeps the task's waker to skip registering it again, and lets it go when the task ends, even where the
/// backend keeps the finished task.
#[test]
fn a_finished_task_holds_no_waker_of_its_own() {
    for abort in [false, true] {
        let (handle, backend) = handle();
        let mut yielded = false;
        let join = handle.spawn(poll_fn(move |cx| {
            if yielded {
                return Poll::Ready(());
            }
            yielded = true;
            cx.waker().wake_by_ref();
            Poll::Pending
        }));
        let mut task = backend.take_tasks().pop().expect("one task");
        let wakes = Arc::new(Wakes::default());
        let waker = Waker::from(Arc::clone(&wakes));
        let mut cx = Context::from_waker(&waker);
        assert!(task.as_mut().poll(&mut cx).is_pending());
        if abort {
            join.abort();
        }
        assert!(task.as_mut().poll(&mut cx).is_ready());
        assert_eq!(Arc::strong_count(&wakes), 2, "aborted: {abort}");
    }
}
