//! Shared process-wide worker thread slot accounting for parallel readers and writers.

use std::num::NonZeroUsize;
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

/// Runs `helper` on up to `most` more threads while the calling thread runs
/// `main`, and returns after all of them end. `main` gets the number of threads
/// that started, which is 0 on a system without threads.
#[inline(never)]
pub fn with_helpers(
    most: usize,
    stack: usize,
    helper: &(dyn Fn() + Sync),
    main: &mut dyn FnMut(usize),
) {
    let cores = std::thread::available_parallelism().map_or(1, NonZeroUsize::get);
    std::thread::scope(|scope| {
        let mut started = 0;
        while started < most
            && let Some(slot) = ThreadSlot::take(cores - 1)
            && std::thread::Builder::new()
                .stack_size(stack)
                .spawn_scoped(scope, move || {
                    let _slot = slot;
                    helper();
                })
                .is_ok()
        {
            started += 1;
        }
        main(started);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use std::sync::atomic::AtomicBool;
    use std::sync::{Mutex, MutexGuard, PoisonError};

    const STACK: usize = 256 << 10;

    /// Only one test at a time can start threads or compare [`ACTIVE`].
    fn one_test() -> MutexGuard<'static, ()> {
        static ONE_TEST: Mutex<()> = Mutex::new(());
        ONE_TEST.lock().unwrap_or_else(PoisonError::into_inner)
    }

    #[test]
    fn helpers_and_the_caller_share_the_work_and_end_before_the_return() {
        let _one_test = one_test();
        let (next, done) = (AtomicUsize::new(0), Mutex::new(Vec::new()));
        let work = || {
            loop {
                let item = next.fetch_add(1, Relaxed);
                if item >= 1_000 {
                    return;
                }
                done.lock().unwrap().push(item);
            }
        };
        with_helpers(3, STACK, &work, &mut |started| {
            assert!(started <= 3);
            work();
        });
        let mut done = done.into_inner().unwrap();
        done.sort_unstable();
        assert_eq!(done, (0..1_000).collect::<Vec<_>>());
    }

    #[test]
    fn no_helper_starts_when_none_is_asked_for() {
        let _one_test = one_test();
        let mut seen = None;
        with_helpers(0, STACK, &|| panic!("a helper ran"), &mut |started| {
            seen = Some(started);
        });
        assert_eq!(seen, Some(0));
    }

    #[test]
    fn all_callers_share_the_threads_of_the_process() {
        let _one_test = one_test();
        let most = std::thread::available_parallelism().map_or(1, NonZeroUsize::get) - 1;
        let end = AtomicBool::new(false);
        let wait = || {
            while !end.load(Relaxed) {
                std::thread::yield_now();
            }
        };
        let mut counts = Vec::new();
        with_helpers(usize::MAX, STACK, &wait, &mut |first| {
            with_helpers(1, STACK, &wait, &mut |second| counts = vec![first, second]);
            end.store(true, Relaxed);
        });
        assert_eq!(counts, [most, 0]);
        assert_eq!(ThreadSlot::active(), 0);
    }

    #[test]
    fn a_helper_that_panics_gives_its_slot_back() {
        let _one_test = one_test();
        let mut count = 0;
        let run = AssertUnwindSafe(|| {
            with_helpers(1, STACK, &|| panic!("a planned panic"), &mut |started| {
                count = started;
            });
        });
        assert_eq!(catch_unwind(run).is_err(), count > 0);
        assert_eq!(ThreadSlot::active(), 0);
    }
}
