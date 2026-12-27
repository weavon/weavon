//! A budget for the steps of one run that can give no output.

use std::cell::Cell;
#[cfg(target_arch = "wasm32")]
use std::mem::ManuallyDrop;
use std::ops::{Deref, DerefMut};
use std::rc::Rc;

use weavon_plugin_sdk::{Failure, Input, has_fuel};

/// This budget fits the limit of a restricted run, and the other fuel of the run
/// is for the output.
const UNITS: u64 = 18_000_000;

/// The fuel that a run keeps for the steps between two questions to the host.
const KEPT_UNITS: u64 = 300_000;
/// The units of small steps that a run spends between two questions to the host.
const UNASKED_UNITS: u64 = 100_000;

/// Asks the host for the fuel of a step of `units`, so the run ends with a status before
/// the host stops it.
///
/// # Errors
///
/// [`Failure::Limit`] when the fuel of the host is not sufficient.
pub fn check_fuel(units: u64) -> Result<(), Failure> {
    let has_fuel = has_fuel(units.saturating_add(KEPT_UNITS));
    has_fuel.then_some(()).ok_or(Failure::Limit)
}

/// A value that a run in WebAssembly keeps until its end. The host releases all the
/// memory of the run in one step, so there a drop of this value does nothing and uses no
/// fuel. In a native program, a drop releases the memory of the value.
#[derive(Debug, Clone, Default)]
pub struct Kept<T>(
    #[cfg(target_arch = "wasm32")] ManuallyDrop<T>,
    #[cfg(not(target_arch = "wasm32"))] T,
);

impl<T> Kept<T> {
    /// Keeps `value`.
    pub fn new(value: T) -> Self {
        #[cfg(target_arch = "wasm32")]
        let value = ManuallyDrop::new(value);
        Kept(value)
    }

    /// Gives the value, which releases its memory again when it drops.
    pub fn into_inner(kept: Self) -> T {
        #[cfg(target_arch = "wasm32")]
        return ManuallyDrop::into_inner(kept.0);
        #[cfg(not(target_arch = "wasm32"))]
        return kept.0;
    }
}

impl<T> Deref for Kept<T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.0
    }
}

impl<T> DerefMut for Kept<T> {
    fn deref_mut(&mut self) -> &mut T {
        &mut self.0
    }
}

/// Ends the use of `value` before the end of the run, with no fuel. See [`Kept`].
pub fn abandon<T>(value: T) {
    let _kept = Kept::new(value);
}

/// Releases the memory of `value` when the host has `units` of fuel. Without this fuel
/// the run is near its end, so the memory stays in use.
pub fn release<T>(value: Kept<T>, units: u64) {
    if check_fuel(units).is_ok() {
        drop(Kept::into_inner(value));
    }
}

/// Collects the parts of a block while the host has fuel. After a failure the run
/// ends, so this does not use fuel to release the parts.
///
/// # Errors
///
/// The first failure of `parts`, and the errors of [`check_fuel`].
pub fn collect<T>(parts: impl IntoIterator<Item = Result<T, Failure>>) -> Result<Vec<T>, Failure> {
    let mut all = Vec::new();
    let result = for_each(parts, |part| {
        all.push(check_fuel(0).and(part)?);
        Ok(())
    });
    if let Err(failure) = result {
        abandon(all);
        return Err(failure);
    }
    Ok(all)
}

/// Runs `step` for each of `items`. After a failure the run ends, so this does not use
/// fuel to release the other items.
///
/// # Errors
///
/// The first failure of `step`.
pub fn for_each<T>(
    items: impl IntoIterator<Item = T>,
    step: impl FnMut(T) -> Result<(), Failure>,
) -> Result<(), Failure> {
    let mut items = items.into_iter();
    let result = items.by_ref().try_for_each(step);
    if result.is_err() {
        abandon(items);
    }
    result
}

/// The fuel that the steps of one run can use. A plugin spends the measured
/// fuel of a step before the step, or after a small group of steps. So a file
/// that gives much work and no output ends with [`Failure::Limit`] before the
/// host stops the plugin. A clone uses the same budget.
#[derive(Debug, Clone)]
pub struct Work(Rc<Left>);

#[derive(Debug)]
struct Left {
    units: Cell<u64>,
    /// The run asks the host again when `units` is not above this number.
    ask_at: Cell<u64>,
}

impl Default for Work {
    fn default() -> Self {
        Work::new(UNITS)
    }
}

impl Work {
    /// The budget of the run of `input`. It scales with the fuel of the host.
    pub fn of(input: &Input) -> Self {
        Work::new(input.scale(UNITS))
    }

    /// A budget of `units`.
    pub fn new(units: u64) -> Self {
        Work(Rc::new(Left {
            units: Cell::new(units),
            ask_at: Cell::new(units.saturating_sub(UNASKED_UNITS)),
        }))
    }

    /// The units that the run can still use.
    pub fn left(&self) -> u64 {
        self.0.units.get()
    }

    /// Takes `units` of fuel for each of `steps`.
    ///
    /// # Errors
    ///
    /// [`Failure::Limit`] when the budget or the host does not have the units.
    pub fn spend(&self, steps: usize, units: u64) -> Result<(), Failure> {
        let units = (steps as u64).saturating_mul(units);
        let left = self.left().checked_sub(units).ok_or(Failure::Limit)?;
        self.0.units.set(left);
        if left > self.0.ask_at.get() {
            return Ok(());
        }
        self.0.ask_at.set(left.saturating_sub(UNASKED_UNITS));
        check_fuel(units)
    }

    /// Adds `units` to the budget, for example after a step that gave output.
    pub fn give_back(&self, units: u64) {
        self.0.units.set(self.left().saturating_add(units));
        let ask_at = self.0.ask_at.get();
        self.0.ask_at.set(ask_at.saturating_add(units));
    }

    /// Makes the budget `units` or smaller.
    pub fn cap(&self, units: u64) {
        self.0.units.set(self.left().min(units));
    }

    /// Runs `step`, which can take at most `units` from the budget.
    pub fn with_cap<T>(&self, units: u64, step: impl FnOnce() -> T) -> T {
        let kept = self.left().saturating_sub(units);
        self.cap(units);
        let result = step();
        self.give_back(kept);
        result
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
    fn a_step_with_a_cap_leaves_the_other_units() {
        let work = Work::new(100);
        assert_eq!(work.with_cap(10, || work.spend(1, 8)), Ok(()));
        assert_eq!(work.left(), 92);
        assert_eq!(work.with_cap(10, || work.spend(1, 11)), Err(Failure::Limit));
        assert_eq!(work.with_cap(1_000, || work.spend(1, 92)), Ok(()));
        assert_eq!(work.left(), 0);
    }

    #[test]
    fn a_product_above_the_largest_number_is_a_limit() {
        assert_eq!(
            Work::default().spend(usize::MAX, u64::MAX),
            Err(Failure::Limit)
        );
    }
}
