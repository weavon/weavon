//! Shared process-wide worker thread slot accounting for parallel readers and writers.

use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

static ACTIVE: AtomicUsize = AtomicUsize::new(0);

/// The right to run one extra worker thread alongside the calling thread.
pub struct ThreadSlot;

impl ThreadSlot {
    /// Reserves one worker slot while fewer than `most` worker threads are active.
    pub fn take(most: usize) -> Option<Self> {
        let active = ACTIVE.fetch_add(1, Relaxed);
        let slot = ThreadSlot;
        (active < most).then_some(slot)
    }

    /// Returns the number of currently reserved worker slots.
    pub fn active() -> usize {
        ACTIVE.load(Relaxed)
    }
}

impl Drop for ThreadSlot {
    fn drop(&mut self) {
        ACTIVE.fetch_sub(1, Relaxed);
    }
}
