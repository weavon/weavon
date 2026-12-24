//! A budget for the steps of one run that can give no output.

use std::cell::Cell;
use std::rc::Rc;

use weavon_plugin_sdk::Failure;

/// A plugin cannot read its fuel limit. This budget fits the limit of a
/// restricted run, and the other fuel of the run is for the output.
const UNITS: u64 = 18_000_000;

/// The fuel that the steps of one run can use. A plugin spends the measured
/// fuel of a step before the step, or after a small group of steps. So a file
/// that gives much work and no output ends with [`Failure::Limit`] before the
/// host stops the plugin. A clone uses the same budget.
#[derive(Debug, Clone)]
pub struct Work {
    left: Rc<Cell<u64>>,
}

impl Default for Work {
    fn default() -> Self {
        Work::new(UNITS)
    }
}

impl Work {
    /// A budget of `units`.
    pub fn new(units: u64) -> Self {
        Work {
            left: Rc::new(Cell::new(units)),
        }
    }

    /// The units that the run can still use.
    pub fn left(&self) -> u64 {
        self.left.get()
    }

    /// Takes `units` of fuel for each of `steps`.
    ///
    /// # Errors
    ///
    /// [`Failure::Limit`] when the budget does not have the units.
    pub fn spend(&self, steps: usize, units: u64) -> Result<(), Failure> {
        let units = (steps as u64).saturating_mul(units);
        let left = self.left.get().checked_sub(units);
        self.left.set(left.ok_or(Failure::Limit)?);
        Ok(())
    }

    /// Adds `units` to the budget, for example after a step that gave output.
    pub fn give_back(&self, units: u64) {
        self.left.set(self.left.get().saturating_add(units));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_clone_uses_the_same_budget() {
        let work = Work::default();
        assert_eq!(work.clone().spend(1, UNITS), Ok(()));
        assert_eq!(work.spend(1, 1), Err(Failure::Limit));
        assert_eq!(work.spend(0, 1), Ok(()));
    }

    #[test]
    fn a_step_can_use_the_units_that_a_step_gave_back() {
        let work = Work::new(10);
        assert_eq!(work.spend(5, 2), Ok(()));
        work.give_back(2);
        assert_eq!(work.left(), 2);
        assert_eq!(work.spend(2, 1), Ok(()));
        assert_eq!(work.spend(1, 1), Err(Failure::Limit));
    }

    #[test]
    fn a_product_above_the_largest_number_is_a_limit() {
        assert_eq!(
            Work::default().spend(usize::MAX, u64::MAX),
            Err(Failure::Limit)
        );
    }
}
