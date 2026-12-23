//! The browser backend: the browser's event loop runs the tasks and its timers wake them.

use std::rc::Rc;

use gloo_timers::future::TimeoutFuture;
use turul_rt_core::{Backend, BoxFuture, Duration, ErasedTask, Instant, RuntimeHandle, SystemTime};

use crate::tasks::Tasks;

/// The longest delay a browser timer takes, in milliseconds. A longer wait is several of them.
const LONGEST_TIMER: u128 = i32::MAX as u128;

/// A runtime on the browser's event loop. Dropping it cancels its tasks, so an application whose work goes on after its
/// start function returns keeps it, or forgets it to keep it for the life of the page.
pub struct Runtime {
    handle: RuntimeHandle,
    tasks: Rc<Tasks>,
}

impl Runtime {
    #[must_use]
    pub fn new() -> Self {
        let tasks = Rc::new(Tasks::default());
        let handle = RuntimeHandle::new(Browser {
            tasks: Rc::clone(&tasks),
        });
        Self { handle, tasks }
    }

    #[must_use]
    pub fn handle(&self) -> RuntimeHandle {
        self.handle.clone()
    }
}

impl Default for Runtime {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for Runtime {
    fn drop(&mut self) {
        self.tasks.close();
    }
}

/// Reports an error that no caller is left to take, as a rejected promise that nothing handles: a browser writes it
/// to its console, and Node ends the process with it.
pub fn report_error(message: &str) {
    drop(js_sys::Promise::reject(&js_sys::Error::new(message)));
}

struct Browser {
    tasks: Rc<Tasks>,
}

impl Backend for Browser {
    fn spawn(&self, task: ErasedTask) {
        // A runtime that has gone drops what it is given, which reports it cancelled.
        if self.tasks.is_closed() {
            return;
        }
        js_sys::futures::spawn_local(self.tasks.bound(task));
    }

    fn sleep_until(&self, deadline: Instant) -> BoxFuture<'static, ()> {
        Box::pin(async move {
            loop {
                let left = deadline.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    return;
                }
                // Rounded up, so that a timer does not fire short of the deadline by its own rounding.
                let millis = left
                    .as_nanos()
                    .div_ceil(Duration::from_millis(1).as_nanos());
                let millis = u32::try_from(millis.min(LONGEST_TIMER)).unwrap_or(u32::MAX);
                TimeoutFuture::new(millis).await;
            }
        })
    }

    #[allow(clippy::disallowed_methods)]
    fn now(&self) -> Instant {
        Instant::now()
    }

    #[allow(clippy::disallowed_methods)]
    fn wall_now(&self) -> SystemTime {
        SystemTime::now()
    }
}
