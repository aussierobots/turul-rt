//! What kind of work a task is, and the builder that says so.

use std::future::Future;

use crate::handle::RuntimeHandle;
use crate::marker::MaybeSend;
use crate::task::JoinHandle;

/// What kind of work a task is. It is the whole priority vocabulary: there are no numeric levels.
///
/// A backend says with [`RuntimeHandle::schedules`] which classes it treats apart. A class it does not treat apart
/// runs as [`TaskClass::User`] does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum TaskClass {
    /// What keeps a server responsive: cancellation, status and the protocol's own traffic. No backend treats it
    /// apart yet.
    Control,
    /// Ordinary asynchronous work: a task whose class is not said.
    #[default]
    User,
    /// Work that computes for long between awaits. The native backend keeps it off the workers that serve I/O when
    /// it has compute workers.
    Cpu,
    /// Work that blocks its thread. There is no blocking pool yet, so no backend treats it apart.
    Blocking,
}

/// Spawns a task with what is said about it: [`RuntimeHandle::task`].
#[must_use = "nothing is spawned until `spawn`"]
#[derive(Debug)]
pub struct TaskBuilder<'a> {
    handle: &'a RuntimeHandle,
    class: TaskClass,
}

impl<'a> TaskBuilder<'a> {
    pub(crate) fn new(handle: &'a RuntimeHandle) -> Self {
        Self {
            handle,
            class: TaskClass::User,
        }
    }

    /// The task's class. It is the task's own: what the task spawns is [`TaskClass::User`] unless it says otherwise.
    pub fn class(mut self, class: TaskClass) -> Self {
        self.class = class;
        self
    }

    /// Spawns the task, as [`RuntimeHandle::spawn`] does.
    pub fn spawn<F>(self, future: F) -> JoinHandle<F::Output>
    where
        F: Future + MaybeSend + 'static,
        F::Output: MaybeSend + 'static,
    {
        self.handle
            .spawn_fallible(self.class, async move { Ok(future.await) })
    }
}
