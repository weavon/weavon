//! The conversion deadline inside one diagram render.
//!
//! [`expand_diagrams`](crate::diagrams::expand_diagrams) checks the deadline
//! before each code block, but one drawing can still run long: the layered
//! layout sweeps a rank order many times, and each label tries many places.
//! The renderers share a [`Budget`] and stop when it is spent.

use std::cell::Cell;
use std::time::Instant;

use weavon_core::Context;
use weavon_core::error::DEADLINE_MESSAGE;

use crate::{StrErr, StrResult};

/// How many steps run between two reads of the clock.
const CHECK_EVERY: usize = 1024;

/// The deadline of one diagram render, shared by its stages.
///
/// The methods take `&self`: a counter in a [`Cell`] lets one budget reach
/// every loop without a chain of `&mut` borrows.
#[derive(Debug)]
pub(crate) struct Budget {
    deadline: Option<Instant>,
    steps: Cell<usize>,
    spent: Cell<bool>,
}

impl Budget {
    /// A budget with no deadline.
    pub(crate) fn none() -> Budget {
        Budget {
            deadline: None,
            steps: Cell::new(0),
            spent: Cell::new(false),
        }
    }

    /// A budget that ends at `deadline`.
    pub(crate) fn until(deadline: Option<Instant>) -> Budget {
        Budget {
            deadline,
            ..Budget::none()
        }
    }

    /// Returns whether the deadline passed, reading the clock now.
    pub(crate) fn is_expired(&self) -> bool {
        Context::check_deadline_at(self.deadline).is_err()
    }

    /// Stops with the deadline message when the deadline passed.
    pub(crate) fn check(&self) -> StrResult<()> {
        if self.is_expired() {
            return Err(StrErr::from(DEADLINE_MESSAGE));
        }
        Ok(())
    }

    /// Counts one step of work and returns whether the budget is spent.
    ///
    /// The clock is read once each [`CHECK_EVERY`] steps, and a passed
    /// deadline is remembered, so a long loop pays one clock read for each
    /// thousand steps.
    pub(crate) fn spent(&self) -> bool {
        if self.spent.get() {
            return true;
        }
        if self.deadline.is_none() {
            return false;
        }
        let steps = self.steps.get().wrapping_add(1);
        self.steps.set(steps);
        if steps.is_multiple_of(CHECK_EVERY) && self.is_expired() {
            self.spent.set(true);
        }
        self.spent.get()
    }

    /// Counts one step and stops when the budget is spent.
    pub(crate) fn step(&self) -> StrResult<()> {
        if self.spent() {
            return Err(StrErr::from(DEADLINE_MESSAGE));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn past() -> Option<Instant> {
        Some(Instant::now() - Duration::from_secs(1))
    }

    fn future() -> Option<Instant> {
        Some(Instant::now() + Duration::from_secs(3600))
    }

    #[test]
    fn a_budget_without_a_deadline_never_spends() {
        let budget = Budget::none();
        for _ in 0..(CHECK_EVERY * 2) {
            assert!(!budget.spent());
        }
        assert!(budget.check().is_ok());
    }

    #[test]
    fn a_passed_deadline_is_seen_at_the_check_and_after_a_thousand_steps() {
        let budget = Budget::until(past());
        assert!(budget.check().is_err());
        for _ in 0..CHECK_EVERY - 1 {
            assert!(!budget.spent());
        }
        assert!(budget.spent());
        assert!(budget.spent(), "the result is remembered");
        assert!(budget.step().is_err());
    }

    #[test]
    fn a_deadline_in_the_future_does_not_spend() {
        let budget = Budget::until(future());
        for _ in 0..(CHECK_EVERY * 2) {
            assert!(!budget.spent());
        }
        assert!(budget.check().is_ok());
        assert!(budget.step().is_ok());
    }
}
