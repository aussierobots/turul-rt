//! Places for reserved work. A limit counts the places held under it. One is taken, or refused at once, and is freed
//! when the [`Reservation`] or the future that holds it is destroyed. Nothing waits for a place.

use std::future::Future;

#[cfg(loom)]
use loom::sync::Arc;
#[cfg(loom)]
use loom::sync::atomic::{AtomicUsize, Ordering};
#[cfg(not(loom))]
use std::sync::Arc;
#[cfg(not(loom))]
use std::sync::atomic::{AtomicUsize, Ordering};

use thiserror::Error;

/// Every place under one limit is taken.
#[derive(Debug, Error)]
#[error("all {max} places are reserved")]
pub struct ReservationsFull {
    max: usize,
}

/// The limit of places that have none.
const UNLIMITED: usize = usize::MAX;

#[derive(Debug)]
struct Count {
    max: AtomicUsize,
    held: AtomicUsize,
}

/// One limit and the places held under it, shared by everything that counts against it.
#[derive(Clone, Debug)]
pub(crate) struct Places(Arc<Count>);

impl Places {
    pub(crate) fn unlimited() -> Self {
        Self(Arc::new(Count {
            max: AtomicUsize::new(UNLIMITED),
            held: AtomicUsize::new(0),
        }))
    }

    /// Sets the limit, unless one has been set.
    pub(crate) fn limit(&self, max: usize) -> bool {
        self.0
            .max
            .compare_exchange(UNLIMITED, max, Ordering::Relaxed, Ordering::Relaxed)
            .is_ok()
    }

    pub(crate) fn take(&self) -> Result<Reservation, ReservationsFull> {
        let max = self.0.max.load(Ordering::Relaxed);
        let mut held = self.0.held.load(Ordering::Relaxed);
        while held < max {
            // Acquire pairs with the release of a place: whoever takes it sees what was done before it was freed.
            match self.0.held.compare_exchange_weak(
                held,
                held + 1,
                Ordering::Acquire,
                Ordering::Relaxed,
            ) {
                Ok(_) => return Ok(Reservation(Some(self.clone()))),
                Err(now) => held = now,
            }
        }
        Err(ReservationsFull { max })
    }
}

/// A place taken under a limit, from [`RuntimeHandle::try_reserve`](crate::RuntimeHandle::try_reserve) or a task
/// scope. Dropping it frees the place.
#[derive(Debug)]
#[must_use = "the place is freed as soon as this is dropped"]
pub struct Reservation(Option<Places>);

impl Reservation {
    /// The place of a limit that was never made, which counts nothing.
    pub(crate) fn uncounted() -> Self {
        Self(None)
    }

    /// `future`, holding this place until `future` is destroyed, however that happens: completed, panicked, cancelled
    /// or dropped before it ran. Spawn what this returns.
    pub fn hold<F: Future>(self, future: F) -> impl Future<Output = F::Output> {
        // Both ways of destroying this take the two in this order, so the place is free only once the work is gone.
        let held = (future, self);
        async move {
            let (future, _place) = held;
            future.await
        }
    }
}

impl Drop for Reservation {
    fn drop(&mut self) {
        if let Some(places) = &self.0 {
            places.0.held.fetch_sub(1, Ordering::Release);
        }
    }
}
