#![forbid(unsafe_code)]

//! Implementations of `Backend` and `TestRuntime` that a third party might write, compiled on every target. On
//! wasm32 they hold a type that is not `Send`, which the traits allow there and refuse on native targets (the
//! compile-fail fixtures in turul-rt-core check the refusal).

use std::future::Future;
use std::io;
use std::marker::PhantomData;

use turul_rt_core::testing::{TestOptions, TestRuntime};
use turul_rt_core::{Backend, BoxFuture, ErasedTask, Instant, SystemTime};

/// Holds a value that is `Send` and `Sync` on native targets and neither on wasm32.
#[cfg(target_family = "wasm")]
type Local = std::rc::Rc<u8>;
#[cfg(not(target_family = "wasm"))]
type Local = u8;

/// A backend that runs nothing.
pub struct Idle {
    _local: Local,
}

impl Idle {
    /// An idle backend.
    pub fn new() -> Self {
        Self {
            _local: Local::from(0),
        }
    }
}

impl Default for Idle {
    fn default() -> Self {
        Self::new()
    }
}

impl Backend for Idle {
    fn spawn(&self, task: ErasedTask) {
        drop(task);
    }

    fn sleep_until(&self, _deadline: Instant) -> BoxFuture<'static, ()> {
        Box::pin(async {})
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

/// A test runtime that cannot run anything.
pub struct Never(PhantomData<Local>);

impl TestRuntime for Never {
    fn new(_options: &TestOptions) -> io::Result<Self> {
        Ok(Self(PhantomData))
    }

    fn block_on<F: Future>(&self, _future: F) -> F::Output {
        unreachable!("this runtime exists to be compiled, not run")
    }
}
