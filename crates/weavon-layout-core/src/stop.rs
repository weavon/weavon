use std::fmt;
use std::panic::{RefUnwindSafe, UnwindSafe};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

enum StopKind {
    Flag(Arc<AtomicBool>),
    Deadline(Instant),
    FlagAndDeadline(Arc<AtomicBool>, Instant),
    Custom(Box<dyn FnMut() -> bool + Send + Sync + UnwindSafe + RefUnwindSafe>),
}

/// A check that ends a layout early, for example on a cancel or at a
/// deadline. The layout calls the check on its first step and then after
/// each 256 steps, and stops when the check returns `true`.
pub struct Stop {
    kind: StopKind,
    steps: usize,
}

impl Stop {
    /// Makes a stop that ends the layout when `check` returns `true`.
    pub fn new(
        check: impl FnMut() -> bool + Send + Sync + UnwindSafe + RefUnwindSafe + 'static,
    ) -> Stop {
        Stop {
            kind: StopKind::Custom(Box::new(check)),
            steps: 0,
        }
    }

    /// Makes a stop that ends the layout at `deadline`.
    pub fn at(deadline: Instant) -> Stop {
        Stop {
            kind: StopKind::Deadline(deadline),
            steps: 0,
        }
    }

    #[doc(hidden)]
    pub fn flag(flag: Arc<AtomicBool>) -> Stop {
        Stop {
            kind: StopKind::Flag(flag),
            steps: 0,
        }
    }

    #[doc(hidden)]
    pub fn flag_and_deadline(flag: Arc<AtomicBool>, deadline: Instant) -> Stop {
        Stop {
            kind: StopKind::FlagAndDeadline(flag, deadline),
            steps: 0,
        }
    }

    /// Counts one step of the layout, and returns `true` when the layout
    /// must stop.
    #[inline(always)]
    pub fn step(&mut self) -> bool {
        let step = self.steps;
        self.steps = step.wrapping_add(1);
        if (step & 255) != 0 {
            return false;
        }
        self.check_slow()
    }

    #[cold]
    #[inline(never)]
    pub(crate) fn check_now(&mut self) -> bool {
        self.steps = self.steps.wrapping_add(1);
        self.check_slow()
    }

    #[cold]
    #[inline(never)]
    fn check_slow(&mut self) -> bool {
        match &mut self.kind {
            StopKind::Flag(flag) => flag.load(Ordering::Relaxed),
            StopKind::Deadline(deadline) => Instant::now() >= *deadline,
            StopKind::FlagAndDeadline(flag, deadline) => {
                flag.load(Ordering::Relaxed) || Instant::now() >= *deadline
            }
            StopKind::Custom(check) => check(),
        }
    }
}

impl fmt::Debug for Stop {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Stop").field("steps", &self.steps).finish()
    }
}
