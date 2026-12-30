//! Everyday operations on the current runtime, for code that holds no handle. Each panics outside a runtime, as
//! [`RuntimeHandle::current`] does.

use std::future::Future;

use turul_rt_core::{
    Duration, Elapsed, Instant, JoinHandle, MaybeSend, RuntimeHandle, Sleep, SpawnBlockingError,
};

/// Spawns a task on the current runtime. It belongs to no scope: dropping the handle detaches it, and it runs on until
/// it finishes, is aborted or the runtime stops. For work a request owns, spawn on a [`TaskScope`](crate::TaskScope).
///
/// ```ignore
/// let answer = spawn(async { 6 * 7 }).await?;
/// ```
pub fn spawn<F>(future: F) -> JoinHandle<F::Output>
where
    F: Future + MaybeSend + 'static,
    F::Output: MaybeSend + 'static,
{
    RuntimeHandle::current().spawn(future)
}

/// Completes once `duration` of the current runtime's clock has passed since the call.
pub fn sleep(duration: Duration) -> Sleep {
    RuntimeHandle::current().sleep(duration)
}

/// Completes at or after `deadline`, on the current runtime's clock.
pub fn sleep_until(deadline: Instant) -> Sleep {
    RuntimeHandle::current().sleep_until(deadline)
}

/// Runs `future` for at most `duration`, on the clock of the runtime that is current when this is first polled. The
/// future is dropped if it has not finished by then. Where the future is a [`JoinHandle`], that stops the waiting and
/// detaches the task: pass `&mut handle` and [`abort`](JoinHandle::abort) it to stop the task too.
pub async fn timeout<F: Future>(duration: Duration, future: F) -> Result<F::Output, Elapsed> {
    RuntimeHandle::current().timeout(duration, future).await
}

/// Runs a synchronous job on the current runtime's blocking threads, as [`RuntimeHandle::spawn_blocking`] does.
pub fn spawn_blocking<F, R>(job: F) -> Result<JoinHandle<R>, SpawnBlockingError>
where
    F: FnOnce() -> R + MaybeSend + 'static,
    R: MaybeSend + 'static,
{
    RuntimeHandle::current().spawn_blocking(job)
}
