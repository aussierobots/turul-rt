//! Which runtime handle is current: the one installed around the task being polled, else the process default.

use std::cell::Cell;

use crate::handle::RuntimeHandle;

thread_local! {
    static CURRENT: Cell<Option<RuntimeHandle>> = const { Cell::new(None) };
}

/// Makes `handle` the current thread's handle and returns the one it replaces.
pub(crate) fn install(handle: Option<RuntimeHandle>) -> Option<RuntimeHandle> {
    CURRENT.with(|current| current.replace(handle))
}

/// The handle installed on this thread, if any. A thread-local destructor may ask after this slot has gone, and is
/// answered that there is none.
pub(crate) fn installed() -> Option<RuntimeHandle> {
    CURRENT
        .try_with(|current| {
            let handle = current.take();
            current.set(handle.clone());
            handle
        })
        .ok()
        .flatten()
}

// The process default is shared by every thread, which needs a `Sync` handle. On wasm32 handles carry no `Send` or
// `Sync` bound and the target runs on one thread, so the default is kept per thread there.
#[cfg(not(target_arch = "wasm32"))]
mod process_default {
    use std::sync::OnceLock;

    use super::RuntimeHandle;

    static DEFAULT: OnceLock<RuntimeHandle> = OnceLock::new();

    pub(crate) fn set(handle: RuntimeHandle) -> Result<(), RuntimeHandle> {
        DEFAULT.set(handle)
    }

    pub(crate) fn get() -> Option<RuntimeHandle> {
        DEFAULT.get().cloned()
    }
}

#[cfg(target_arch = "wasm32")]
mod process_default {
    use std::cell::OnceCell;

    use super::RuntimeHandle;

    thread_local! {
        static DEFAULT: OnceCell<RuntimeHandle> = const { OnceCell::new() };
    }

    pub(crate) fn set(handle: RuntimeHandle) -> Result<(), RuntimeHandle> {
        DEFAULT.with(|default| default.set(handle))
    }

    pub(crate) fn get() -> Option<RuntimeHandle> {
        DEFAULT.with(|default| default.get().cloned())
    }
}

pub(crate) use process_default::{get as default, set as set_default};
