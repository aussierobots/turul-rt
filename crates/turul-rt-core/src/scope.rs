//! Task scopes. A scope owns the tasks spawned through it and cancels them when it closes.

use std::future::Future;

use crate::blocking::SpawnBlockingError;
use crate::cancel::{CancellationToken, CancelledFuture};
use crate::class::TaskBuilder;
use crate::handle::RuntimeHandle;
use crate::marker::MaybeSend;
use crate::reserve::{Places, Reservation, ReservationsFull};
use crate::task::JoinHandle;

/// Owns the tasks spawned through it. Dropping the scope, or calling [`TaskScope::cancel`], cancels them at their next
/// poll boundary. A child scope is cancelled with its parent; cancelling a child leaves the parent running.
pub struct TaskScope {
    handle: RuntimeHandle,
    token: CancellationToken,
    // `None` where no limit was set, so that such a scope allocates nothing for one.
    places: Option<Places>,
}

impl TaskScope {
    pub(crate) fn new(handle: RuntimeHandle) -> Self {
        Self {
            handle,
            token: CancellationToken::new(),
            places: None,
        }
    }

    /// Spawns a task owned by this scope. Its handle reports `Err(JoinError::Cancelled)` if the scope cancels first.
    pub fn spawn<F>(&self, future: F) -> JoinHandle<F::Output>
    where
        F: Future + MaybeSend + 'static,
        F::Output: MaybeSend + 'static,
    {
        self.handle().spawn(future)
    }

    /// Runs `job` as [`RuntimeHandle::spawn_blocking`] does, owned by this scope: cancelling the scope stops it while
    /// it waits for a thread, and does not stop it once it has started.
    pub fn spawn_blocking<F, R>(&self, job: F) -> Result<JoinHandle<R>, SpawnBlockingError>
    where
        F: FnOnce() -> R + MaybeSend + 'static,
        R: MaybeSend + 'static,
    {
        self.handle.blocking_job(Some(self.token.clone()), job)
    }

    /// A task to spawn on this scope with what is said about it, such as its [`TaskClass`](crate::TaskClass). It is owned and cancelled
    /// as one spawned by [`TaskScope::spawn`].
    pub fn task(&self) -> TaskBuilder<'_> {
        TaskBuilder::scoped(&self.handle, self.token.clone())
    }

    /// A handle that spawns on this scope and sees its cancellation without owning it: dropping the handle does not
    /// cancel the scope, and a task that holds one is still cancelled with the scope.
    pub fn handle(&self) -> ScopeHandle {
        ScopeHandle {
            runtime: self.handle.clone(),
            token: self.token.clone(),
            places: self.places.clone(),
        }
    }

    /// Opens a child scope. Cancelling this scope cancels the child; cancelling the child does not reach this scope.
    pub fn child(&self) -> TaskScope {
        self.handle().child()
    }

    /// Cancels every task this scope owns, now.
    pub fn cancel(&self) {
        self.token.cancel();
    }

    /// The same scope, allowing at most `max` reservations to be held on it at once. It is a limit of its own: it is not
    /// the runtime's, nor a child scope's. It is set where the scope is made: a handle taken before this call does not
    /// have it.
    pub fn max_reserved_tasks(mut self, max: usize) -> Self {
        self.places.get_or_insert_with(Places::unlimited).limit(max);
        self
    }

    /// Takes one of this scope's places, or says at once that every one is taken. A scope with no limit refuses
    /// nothing. Spawn [`Reservation::hold`] of the work.
    pub fn try_reserve(&self) -> Result<Reservation, ReservationsFull> {
        take(self.places.as_ref())
    }
}

/// A non-owning reference to a [`TaskScope`]. Clones share the scope.
#[derive(Clone)]
pub struct ScopeHandle {
    runtime: RuntimeHandle,
    token: CancellationToken,
    places: Option<Places>,
}

impl ScopeHandle {
    /// Spawns a task on the scope. Its handle reports `Err(JoinError::Cancelled)` if the scope cancels first, and a
    /// task spawned after the scope was cancelled is dropped without being polled.
    pub fn spawn<F>(&self, future: F) -> JoinHandle<F::Output>
    where
        F: Future + MaybeSend + 'static,
        F::Output: MaybeSend + 'static,
    {
        self.task().spawn(future)
    }

    /// Runs `job` on the scope, as [`TaskScope::spawn_blocking`] does.
    pub fn spawn_blocking<F, R>(&self, job: F) -> Result<JoinHandle<R>, SpawnBlockingError>
    where
        F: FnOnce() -> R + MaybeSend + 'static,
        R: MaybeSend + 'static,
    {
        self.runtime.blocking_job(Some(self.token.clone()), job)
    }

    /// A task to spawn on the scope with what is said about it, such as its [`TaskClass`](crate::TaskClass).
    pub fn task(&self) -> TaskBuilder<'_> {
        TaskBuilder::scoped(&self.runtime, self.token.clone())
    }

    /// Opens a child scope that this scope's cancellation reaches.
    pub fn child(&self) -> TaskScope {
        TaskScope {
            handle: self.runtime.clone(),
            token: self.token.child_token(),
            places: None,
        }
    }

    /// Completes once the scope is cancelled.
    pub fn cancelled(&self) -> CancelledFuture {
        self.token.cancelled()
    }

    /// Whether the scope has been cancelled.
    pub fn is_cancelled(&self) -> bool {
        self.token.is_cancelled()
    }

    /// Takes one of the scope's places, as [`TaskScope::try_reserve`] does.
    pub fn try_reserve(&self) -> Result<Reservation, ReservationsFull> {
        take(self.places.as_ref())
    }
}

fn take(places: Option<&Places>) -> Result<Reservation, ReservationsFull> {
    places.map_or_else(|| Ok(Reservation::uncounted()), Places::take)
}

impl Drop for TaskScope {
    fn drop(&mut self) {
        self.token.cancel();
    }
}
