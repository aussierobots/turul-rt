#![forbid(unsafe_code)]

//! The tokio backend for turul-rt-core, and the only crate that depends on tokio.
//!
//! It maps the turul-rt-core contract onto tokio's multi-thread and current-thread runtimes. No tokio type is public:
//! [`Runtime`] and the [`RuntimeHandle`] it returns are the surface.

use std::future::Future;
use std::io;

pub mod net;

use turul_rt_core::testing::{TestOptions, TestRuntime};
use turul_rt_core::{Backend, BoxFuture, ErasedTask, Instant, RuntimeHandle, SystemTime};

/// A tokio runtime with the I/O and timer drivers enabled (`enable_all`).
///
/// It may be dropped anywhere. Dropped where a tokio runtime is current (in a task, a `block_on`, a blocking-pool
/// thread or a thread that has entered a handle, of this runtime or another), it is told to stop and is not waited for:
/// the tasks still pending are cancelled shortly after. Dropped anywhere else, the drop returns once they are, which in
/// a task of another backend holds that task's thread until then.
pub struct Runtime {
    /// Present until `drop` takes it.
    inner: Option<tokio::runtime::Runtime>,
    handle: RuntimeHandle,
}

fn no_workers() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        "a multi-thread runtime needs at least one worker thread",
    )
}

/// The interval `name` asks for, from its value: `None` when it is not set.
#[cfg(feature = "tuning")]
fn interval(name: &str, value: Option<std::ffi::OsString>) -> io::Result<Option<u32>> {
    let Some(value) = value else {
        return Ok(None);
    };
    match value.to_str().and_then(|text| text.parse().ok()) {
        // Tokio panics on a `global_queue_interval` of nought, and nought is no interval for either.
        Some(ticks) if ticks > 0 => Ok(Some(ticks)),
        _ => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{name} takes a whole number above nought, not {value:?}"),
        )),
    }
}

/// Whether `name` switches on a setting that tokio offers only to a build with `--cfg tokio_unstable`.
#[cfg(feature = "tuning")]
fn switch(name: &str, value: Option<std::ffi::OsString>) -> io::Result<bool> {
    match value {
        None => Ok(false),
        Some(value) if value == "1" && cfg!(tokio_unstable) => Ok(true),
        Some(value) => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{name} takes 1, in a build with `--cfg tokio_unstable`, not {value:?}"),
        )),
    }
}

#[cfg(feature = "tuning")]
fn tune(builder: &mut tokio::runtime::Builder) -> io::Result<()> {
    let read = |name| interval(name, std::env::var_os(name));
    if let Some(ticks) = read("TURUL_RT_TOKIO_EVENT_INTERVAL")? {
        builder.event_interval(ticks);
    }
    if let Some(ticks) = read("TURUL_RT_TOKIO_GLOBAL_QUEUE_INTERVAL")? {
        builder.global_queue_interval(ticks);
    }
    if let Some(events) = read("TURUL_RT_TOKIO_BUSY_EVENTS")? {
        builder.max_io_events_per_busy_tick(events as usize);
    }
    let on = |name| switch(name, std::env::var_os(name));
    let eager_handoff = on("TURUL_RT_TOKIO_EAGER_DRIVER_HANDOFF")?;
    let no_lifo_slot = on("TURUL_RT_TOKIO_DISABLE_LIFO_SLOT")?;
    #[cfg(tokio_unstable)]
    {
        if eager_handoff {
            builder.enable_eager_driver_handoff();
        }
        if no_lifo_slot {
            builder.disable_lifo_slot();
        }
    }
    #[cfg(not(tokio_unstable))]
    let _ = (eager_handoff, no_lifo_slot);
    Ok(())
}

#[cfg(all(test, feature = "tuning"))]
mod tests {
    use super::interval;

    #[test]
    fn an_interval_is_a_whole_number_above_nought() {
        let of = |text: &str| interval("NAME", Some(text.into()));
        assert_eq!(interval("NAME", None).ok(), Some(None));
        assert_eq!(of("31").ok(), Some(Some(31)));
        for wrong in ["0", "", "-1", "1.5", "often"] {
            assert!(of(wrong).is_err(), "{wrong:?} was taken");
        }
    }
}

impl Runtime {
    /// A work-stealing runtime with `workers` worker threads.
    pub fn multi_thread(workers: usize) -> io::Result<Self> {
        if workers == 0 {
            return Err(no_workers());
        }
        let mut builder = tokio::runtime::Builder::new_multi_thread();
        builder.worker_threads(workers).enable_all();
        #[cfg(feature = "tuning")]
        tune(&mut builder)?;
        Ok(Self::new(builder.build()?))
    }

    /// A single-threaded runtime, driven by [`Runtime::block_on`].
    pub fn current_thread() -> io::Result<Self> {
        let mut builder = tokio::runtime::Builder::new_current_thread();
        builder.enable_all();
        #[cfg(feature = "tuning")]
        tune(&mut builder)?;
        Ok(Self::new(builder.build()?))
    }

    fn new(inner: tokio::runtime::Runtime) -> Self {
        let handle = RuntimeHandle::new(TokioBackend {
            handle: inner.handle().clone(),
        });
        Self {
            inner: Some(inner),
            handle,
        }
    }

    /// The handle for this runtime. Every call returns a clone of the same handle. Tasks spawned through it
    /// stop when this runtime is dropped.
    pub fn handle(&self) -> RuntimeHandle {
        self.handle.clone()
    }

    /// Drives `future` to completion on the calling thread. `RuntimeHandle::current()` returns this runtime's handle
    /// inside it, as it does inside spawned tasks.
    pub fn block_on<F: Future>(&self, future: F) -> F::Output {
        let _entered = self.handle.enter();
        self.inner
            .as_ref()
            .expect("only `drop` takes the runtime")
            .block_on(future)
    }
}

impl Drop for Runtime {
    fn drop(&mut self) {
        // tokio panics when a runtime is dropped where the thread must not block, which is inside any of its tasks or
        // `block_on`, and gives no way to ask. So the drop does not wait wherever a tokio runtime is current; elsewhere
        // the field drops as tokio's runtime does, which waits.
        if tokio::runtime::Handle::try_current().is_ok()
            && let Some(inner) = self.inner.take()
        {
            inner.shutdown_background();
        }
    }
}

impl TestRuntime for Runtime {
    fn new(options: &TestOptions) -> io::Result<Self> {
        let mut builder = match options.worker_threads {
            Some(workers) => {
                let mut builder = tokio::runtime::Builder::new_multi_thread();
                builder.worker_threads(workers);
                builder
            }
            None => tokio::runtime::Builder::new_current_thread(),
        };
        builder.enable_all();
        if options.start_paused {
            Self::pause(&mut builder, options)?;
        }
        Ok(Self::new(builder.build()?))
    }

    fn block_on<F: Future>(&self, future: F) -> F::Output {
        Self::block_on(self, future)
    }
}

impl Runtime {
    #[cfg(feature = "test-util")]
    fn pause(builder: &mut tokio::runtime::Builder, options: &TestOptions) -> io::Result<()> {
        if options.worker_threads.is_some() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "a paused clock needs a runtime that runs on the test thread, so `worker_threads` cannot be set",
            ));
        }
        builder.start_paused(true);
        Ok(())
    }

    #[cfg(not(feature = "test-util"))]
    fn pause(_: &mut tokio::runtime::Builder, _: &TestOptions) -> io::Result<()> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "`start_paused` needs the `test-util` feature of turul-rt-tokio",
        ))
    }
}

/// Moves a paused clock forward by `duration`. Timers that fall due in that span fire, in deadline order, before this
/// returns. Call it inside a runtime that was built with `start_paused`.
#[cfg(feature = "test-util")]
pub async fn advance(duration: turul_rt_core::Duration) {
    tokio::time::advance(duration).await;
}

struct TokioBackend {
    handle: tokio::runtime::Handle,
}

/// Whether `handle` belongs to a runtime of this backend.
#[must_use]
pub fn is_backend_of(handle: &RuntimeHandle) -> bool {
    handle.backend::<TokioBackend>().is_some()
}

impl Backend for TokioBackend {
    fn spawn(&self, task: ErasedTask) {
        // The task reports its own result and is aborted through its own handle, so tokio's join handle is not kept.
        drop(self.handle.spawn(task));
    }

    fn sleep_until(&self, deadline: Instant) -> BoxFuture<'static, ()> {
        // A tokio sleep binds to the runtime that is current when it is built, so build it inside this one.
        let _entered = self.handle.enter();
        Box::pin(tokio::time::sleep_until(tokio::time::Instant::from_std(
            deadline,
        )))
    }

    fn now(&self) -> Instant {
        tokio::time::Instant::now().into_std()
    }

    // Backend crates read the wall clock; clippy.toml forbids it elsewhere.
    #[allow(clippy::disallowed_methods)]
    fn wall_now(&self) -> SystemTime {
        SystemTime::now()
    }
}
