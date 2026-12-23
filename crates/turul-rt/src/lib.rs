#![forbid(unsafe_code)]
// A build with no backend still compiles, so that the choice can be checked in one; there is then nothing to start, and
// what would start it is unreachable.
#![cfg_attr(
    not(any(feature = "native", feature = "tokio")),
    allow(
        dead_code,
        unused_variables,
        unused_mut,
        unreachable_code,
        clippy::match_single_binding,
        clippy::drop_non_drop
    )
)]

//! `turul-rt`: the runtime an application starts and uses. It re-exports the contract, `turul-rt-core`, and is the one
//! place that knows which backends exist. Cargo features make backends available and add to one another; which one a
//! runtime runs on is chosen when it is built, by [`Builder::backend`] or else the environment variable [`BACKEND`]. A
//! program holds a [`Runtime`] and a `RuntimeHandle` and names no backend type. [`macro@main`] builds one through the
//! same [`Builder`]. A library depends on the contract, not on this crate.

// The attributes expand to `::turul_rt`, which this crate's own tests must resolve.
#[cfg(test)]
extern crate self as turul_rt;

pub mod net;

use std::future::Future;
use std::io;

pub use turul_rt_core::*;
pub use turul_rt_macros::{main, test};

/// What an application imports, for `use turul_rt::prelude::*;`: the contract's everyday items, the [`Runtime`] and
/// its sockets. It names no backend, and holds the same items whatever features are on.
pub mod prelude {
    pub use turul_rt_core::prelude::*;

    pub use crate::Runtime;
    pub use crate::net::Net;
}

/// What only the native backend takes, for [`Builder::native`]. It is experimental.
#[cfg(feature = "native")]
pub mod native {
    pub use turul_rt_native::{Driver, Options, Scheduler, Turn};
}

/// The environment variable that names the backend to run on.
pub const BACKEND: &str = "TURUL_BACKEND";

/// The backend a runtime starts on when none is named.
const DEFAULT: &str = "native";

/// What a backend is asked to start.
struct Settings {
    /// `None` for a current-thread runtime.
    workers: Option<usize>,
    /// The name of one of the backend's schedulers, when one is asked for.
    scheduler: Option<String>,
    /// What only the native backend takes.
    #[cfg(feature = "native")]
    native: Option<turul_rt_native::Options>,
}

type Start = fn(&Settings) -> io::Result<Inner>;

/// Every backend this build contains, by name. The order says nothing: none has precedence over another.
const BACKENDS: &[(&str, Start)] = &[
    #[cfg(feature = "native")]
    ("native", start_native),
    #[cfg(feature = "tokio")]
    ("tokio", start_tokio),
];

#[cfg(feature = "native")]
fn start_native(settings: &Settings) -> io::Result<Inner> {
    let mut options = settings.native.unwrap_or_default();
    if let Some(name) = &settings.scheduler {
        if options.named_scheduler().is_some() {
            return Err(invalid(
                "a scheduler is named twice, by `scheduler` and by the native options",
            ));
        }
        let scheduler = turul_rt_native::Scheduler::parse(name)
            .ok_or_else(|| unsupported(format!("native has no scheduler {name:?}")))?;
        options = options.scheduler(scheduler);
    }
    Ok(Inner::Native(match settings.workers {
        Some(workers) => turul_rt_native::Runtime::multi_thread_with(options, workers)?,
        None => turul_rt_native::Runtime::current_thread_with(options)?,
    }))
}

#[cfg(feature = "tokio")]
fn start_tokio(settings: &Settings) -> io::Result<Inner> {
    if let Some(name) = &settings.scheduler {
        return Err(unsupported(format!(
            "tokio has no scheduler to choose, so not {name:?}"
        )));
    }
    Ok(Inner::Tokio(match settings.workers {
        Some(workers) => turul_rt_tokio::Runtime::multi_thread(workers)?,
        None => turul_rt_tokio::Runtime::current_thread()?,
    }))
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message.to_owned())
}

fn unsupported(message: String) -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, message)
}

/// The names of the backends this build contains.
#[must_use]
pub fn available() -> Vec<&'static str> {
    BACKENDS.iter().map(|(name, _)| *name).collect()
}

/// Which of `available` to run on, given what was asked for. A name that is asked for must be there. With none asked
/// for it is [`DEFAULT`], and a build without that fails: falling back to whatever else is there would change what runs
/// once another feature added the default.
fn choose<'a>(asked: Option<&str>, available: &[&'a str]) -> io::Result<&'a str> {
    let name = asked.unwrap_or(DEFAULT);
    available
        .iter()
        .find(|backend| **backend == name)
        .copied()
        .ok_or_else(|| {
            let why = match asked {
                Some(name) => format!("the backend {name:?} is not in this build"),
                None => format!("{BACKEND} is not set and {DEFAULT:?} is not in this build"),
            };
            unsupported(format!("{why}; it contains {available:?}"))
        })
}

/// Which backend something belongs to, without the runtime.
#[derive(Clone, Copy, Debug)]
enum Kind {
    #[cfg(feature = "native")]
    Native,
    #[cfg(feature = "tokio")]
    Tokio,
}

impl Kind {
    /// The backend `handle` belongs to, if this build has its sockets.
    fn of(handle: &RuntimeHandle) -> io::Result<Self> {
        #[cfg(feature = "native")]
        if turul_rt_native::is_backend_of(handle) {
            return Ok(Self::Native);
        }
        #[cfg(feature = "tokio")]
        if turul_rt_tokio::is_backend_of(handle) {
            return Ok(Self::Tokio);
        }
        Err(unsupported(
            "there are no sockets in this build for the current runtime's backend".to_owned(),
        ))
    }
}

enum Inner {
    #[cfg(feature = "native")]
    Native(turul_rt_native::Runtime),
    #[cfg(feature = "tokio")]
    Tokio(turul_rt_tokio::Runtime),
}

/// Sets up a [`Runtime`]. Unset, it is a multi-thread runtime with a worker for each processor, on the backend
/// [`BACKEND`] names or the default one.
#[derive(Debug, Default, Clone)]
#[must_use]
pub struct Builder {
    backend: Option<String>,
    scheduler: Option<String>,
    worker_threads: Option<usize>,
    current_thread: bool,
    #[cfg(feature = "native")]
    native: Option<native::Options>,
}

impl Builder {
    /// Runs on the backend called `name`, whatever the environment says.
    pub fn backend(mut self, name: impl Into<String>) -> Self {
        self.backend = Some(name.into());
        self
    }

    /// Uses the backend's scheduler called `name`. Which schedulers there are is the backend's affair, and not every
    /// backend has a choice.
    pub fn scheduler(mut self, name: impl Into<String>) -> Self {
        self.scheduler = Some(name.into());
        self
    }

    /// Sets what only the native backend takes: its scheduler, driver and turns. They are experimental. A runtime
    /// that is to run on another backend refuses them.
    #[cfg(feature = "native")]
    pub fn native(mut self, options: native::Options) -> Self {
        self.native = Some(options);
        self
    }

    /// The number of worker threads of a multi-thread runtime.
    pub fn worker_threads(mut self, workers: usize) -> Self {
        self.worker_threads = Some(workers);
        self
    }

    /// Runs tasks on the thread that drives the runtime, with no worker threads.
    pub fn current_thread(mut self) -> Self {
        self.current_thread = true;
        self
    }

    /// Starts the runtime. It fails where the backend or the scheduler asked for is not in this build, and where a
    /// setting does not apply.
    pub fn build(self) -> io::Result<Runtime> {
        let asked = match self.backend {
            Some(name) => Some(name),
            None => environment()?,
        };
        let name = choose(asked.as_deref(), &available())?;
        let (_, start) = BACKENDS
            .iter()
            .find(|(backend, _)| *backend == name)
            .expect("chosen from the backends listed");
        #[cfg(feature = "native")]
        if self.native.is_some() && name != "native" {
            return Err(unsupported(format!(
                "the native backend's settings do not apply to {name}"
            )));
        }
        let workers = match (self.current_thread, self.worker_threads) {
            (true, Some(_)) => {
                return Err(invalid("a current-thread runtime has no worker threads"));
            }
            (true, None) => None,
            (false, Some(workers)) => Some(workers),
            (false, None) => Some(std::thread::available_parallelism()?.get()),
        };
        start(&Settings {
            workers,
            scheduler: self.scheduler,
            #[cfg(feature = "native")]
            native: self.native,
        })
        .map(Runtime)
    }
}

/// What [`BACKEND`] names, if it is set.
fn environment() -> io::Result<Option<String>> {
    match std::env::var(BACKEND) {
        Ok(name) => Ok(Some(name)),
        Err(std::env::VarError::NotPresent) => Ok(None),
        Err(error) => Err(io::Error::new(io::ErrorKind::InvalidInput, error)),
    }
}

/// A runtime on the chosen backend. The type is the same whichever backends a build contains.
pub struct Runtime(Inner);

/// Calls one method on whichever backend's runtime this is.
macro_rules! on_backend {
    ($self:ident, $runtime:ident => $call:expr) => {
        match $self.0 {
            #[cfg(feature = "native")]
            Inner::Native(ref $runtime) => $call,
            #[cfg(feature = "tokio")]
            Inner::Tokio(ref $runtime) => $call,
        }
    };
}

impl Runtime {
    pub fn builder() -> Builder {
        Builder::default()
    }

    /// The handle tasks are spawned through.
    #[must_use]
    pub fn handle(&self) -> RuntimeHandle {
        on_backend!(self, runtime => runtime.handle())
    }

    /// Drives `future` on the calling thread until it completes, with this runtime current.
    pub fn block_on<F: Future>(&self, future: F) -> F::Output {
        on_backend!(self, runtime => runtime.block_on(future))
    }

    fn kind(&self) -> Kind {
        match self.0 {
            #[cfg(feature = "native")]
            Inner::Native(_) => Kind::Native,
            #[cfg(feature = "tokio")]
            Inner::Tokio(_) => Kind::Tokio,
        }
    }

    /// The name of the backend this runtime runs on.
    #[must_use]
    pub fn backend(&self) -> &'static str {
        match self.kind() {
            #[cfg(feature = "native")]
            Kind::Native => "native",
            #[cfg(feature = "tokio")]
            Kind::Tokio => "tokio",
        }
    }

    /// Sockets of this runtime's backend, which belong to this runtime.
    #[must_use]
    pub fn net(&self) -> net::Net {
        net::Net::new(self.kind(), self.handle())
    }

    /// What the scheduler has done, for a measurement: empty where nothing is counted.
    #[doc(hidden)]
    #[must_use]
    pub fn counts(&self) -> Vec<(&'static str, u64)> {
        match self.0 {
            #[cfg(all(feature = "native", feature = "counters"))]
            Inner::Native(ref runtime) => runtime.counts(),
            #[cfg(all(feature = "native", not(feature = "counters")))]
            Inner::Native(_) => Vec::new(),
            #[cfg(feature = "tokio")]
            Inner::Tokio(_) => Vec::new(),
        }
    }

    /// How often the scheduler has woken a worker, for a measurement: `None` where it is not known.
    #[doc(hidden)]
    #[must_use]
    pub fn wake_ups(&self) -> Option<usize> {
        match self.0 {
            #[cfg(feature = "native")]
            Inner::Native(ref runtime) => runtime.wake_ups(),
            #[cfg(feature = "tokio")]
            Inner::Tokio(_) => None,
        }
    }
}

#[cfg(test)]
mod tests;
