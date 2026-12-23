#![allow(
    unexpected_cfgs,
    reason = "the Kani verifier sets the configuration `kani`"
)]

use std::cell::Cell;
use std::num::NonZeroU64;
use std::rc::Rc;
use std::time::Instant;

use crate::error::{Halt, Limit};

/// The limits of one [`Engine`](crate::Engine). A run that reaches a limit
/// stops with [`Halt::Limit`].
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// The largest number of steps. One step reads one token, one input
    /// character or one word of a token list. The default is sufficient for the
    /// source of the LaTeX kernel, which takes approximately 654,000,000 steps,
    /// and for 100 papers from arXiv, which take 732,565,317 steps or less. A
    /// macro that calls itself forever reaches the default in seconds. Use
    /// [`deadline`](Limits::deadline) or [`Config::cancel`](crate::Config::cancel)
    /// to stop a run after a time.
    pub steps: u64,
    /// The largest nesting depth of expansions that wait for a different
    /// expansion, for example `\csname` in `\csname`, and of the groups in a
    /// pattern of `\pdfmatch`.
    pub nesting: usize,
    /// The largest number of open token lists, macro calls and files.
    pub input_depth: usize,
    /// The largest number of tokens that wait in a list that is not complete,
    /// that a command gave back to the input, or that `\aftergroup` keeps. It
    /// is also the largest size of the text of one token list.
    pub pending_tokens: usize,
    /// The largest number of values that the open groups restore.
    pub saved_values: usize,
    /// The largest number of open groups and of open conditionals.
    pub open_blocks: usize,
    /// The largest number of boxes and formulas in each other.
    pub box_nesting: usize,
    /// The largest number of control sequence names.
    pub names: usize,
    /// The largest size, in bytes, of all macros, token lists, names, open
    /// files, fonts, registers, code tables, saved values, boxes and pages
    /// together.
    pub live_bytes: usize,
    /// The largest size, in bytes, of one input file.
    pub file_bytes: usize,
    /// The largest size, in bytes, of all messages and written files together,
    /// and of the result of [`Engine::run_text`](crate::Engine::run_text).
    pub output_bytes: usize,
    /// The largest number of problems that a run reports before it stops.
    pub problems: usize,
    /// The time at which the run stops.
    pub deadline: Option<Instant>,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            steps: 1_000_000_000,
            nesting: 400,
            input_depth: 10_000,
            pending_tokens: 4_000_000,
            saved_values: 400_000,
            open_blocks: 10_000,
            box_nesting: 200,
            names: 600_000,
            live_bytes: 256 << 20,
            file_bytes: 32 << 20,
            output_bytes: 32 << 20,
            problems: 1_000,
            deadline: None,
        }
    }
}

/// Each loop of the engine calls [`Budget::spend`], or walks a list whose words
/// it already paid for. The number of steps thus falls to zero, and each run
/// ends.
#[derive(Debug)]
pub(crate) struct Budget {
    left: u64,
}

impl Budget {
    pub(crate) fn new(steps: u64) -> Self {
        Budget { left: steps }
    }

    pub(crate) fn left(&self) -> u64 {
        self.left
    }

    pub(crate) fn spend(&mut self, cost: NonZeroU64) -> Result<(), Halt> {
        match self.left.checked_sub(cost.get()) {
            Some(left) => {
                self.left = left;
                Ok(())
            }
            None => {
                self.left = 0;
                Err(Halt::Limit(Limit::Steps))
            }
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Meter(Rc<Count>);

#[derive(Debug)]
struct Count {
    used: Cell<usize>,
    limit: usize,
    kind: Limit,
}

impl Meter {
    pub(crate) fn new(limit: usize, kind: Limit) -> Self {
        let used = Cell::new(0);
        Meter(Rc::new(Count { used, limit, kind }))
    }

    pub(crate) fn keep(&self, count: usize) -> Result<(), Halt> {
        match self.used().checked_add(count) {
            Some(used) if used <= self.0.limit => {
                self.0.used.set(used);
                Ok(())
            }
            _ => Err(Halt::Limit(self.0.kind)),
        }
    }

    pub(crate) fn release(&self, count: usize) {
        self.0.used.set(self.used() - count);
    }

    pub(crate) fn lease(&self, count: usize) -> Result<Lease, Halt> {
        self.keep(count)?;
        Ok(Lease {
            meter: self.clone(),
            count,
        })
    }

    pub(crate) fn check_room(&self, count: usize) -> Result<(), Halt> {
        self.lease(count).map(drop)
    }

    pub(crate) fn used(&self) -> usize {
        self.0.used.get()
    }
}

#[derive(Debug)]
pub(crate) struct Lease {
    meter: Meter,
    count: usize,
}

impl Drop for Lease {
    fn drop(&mut self) {
        self.meter.release(self.count);
    }
}

#[derive(Debug)]
pub(crate) struct MeteredVec<T> {
    items: Vec<T>,
    lease: Lease,
}

impl<T> MeteredVec<T> {
    pub(crate) fn new(meter: &Meter) -> Self {
        MeteredVec {
            items: Vec::new(),
            lease: Lease {
                meter: meter.clone(),
                count: 0,
            },
        }
    }

    pub(crate) fn reserve(&mut self, len: usize) -> Result<(), Halt> {
        let capacity = self.items.capacity();
        if len <= capacity {
            return Ok(());
        }
        let capacity = len.max(2 * capacity);
        let bytes = capacity.saturating_mul(size_of::<T>());
        let lease = self.lease.meter.lease(bytes)?;
        self.items.reserve_exact(capacity - self.items.len());
        self.lease = lease;
        Ok(())
    }

    pub(crate) fn push(&mut self, item: T) -> Result<(), Halt> {
        self.reserve(self.items.len() + 1)?;
        self.items.push(item);
        Ok(())
    }

    pub(crate) fn extend_from_slice(&mut self, items: &[T]) -> Result<(), Halt>
    where
        T: Copy,
    {
        self.reserve(self.items.len().saturating_add(items.len()))?;
        self.items.extend_from_slice(items);
        Ok(())
    }

    pub(crate) fn into_vec(self) -> Vec<T> {
        self.items
    }

    pub(crate) fn pop(&mut self) -> Option<T> {
        self.items.pop()
    }

    pub(crate) fn truncate(&mut self, len: usize) {
        self.items.truncate(len);
    }

    pub(crate) fn drain(
        &mut self,
        range: impl std::ops::RangeBounds<usize>,
    ) -> std::vec::Drain<'_, T> {
        self.items.drain(range)
    }

    pub(crate) fn shrink(&mut self) -> Result<(), Halt> {
        if self.items.capacity() == self.items.len() {
            return Ok(());
        }
        // The old and the new memory exist at the same time.
        let bytes = self.items.len() * size_of::<T>();
        let lease = self.lease.meter.lease(bytes)?;
        self.items.shrink_to_fit();
        self.lease = lease;
        Ok(())
    }

    pub(crate) fn grow_to(&mut self, len: usize, new: impl FnMut() -> T) -> Result<(), Halt> {
        if self.items.len() < len {
            self.reserve(len)?;
            self.items.resize_with(len, new);
        }
        Ok(())
    }
}

impl<T> std::ops::Deref for MeteredVec<T> {
    type Target = [T];

    fn deref(&self) -> &[T] {
        &self.items
    }
}

impl<T> std::ops::DerefMut for MeteredVec<T> {
    fn deref_mut(&mut self) -> &mut [T] {
        &mut self.items
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type Spend = fn(&mut Budget, NonZeroU64) -> Result<(), Halt>;

    fn broken_call(spend: Spend) -> Option<(u64, u64)> {
        const EDGES: [u64; 6] = [
            u32::MAX as u64,
            1 << 32,
            i64::MAX as u64,
            1 << 63,
            u64::MAX - 1,
            u64::MAX,
        ];
        let numbers = || (0..=300).chain(EDGES);
        numbers()
            .flat_map(|steps| numbers().map(move |cost| (steps, cost)))
            .find(|(steps, cost)| {
                let Some(cost) = NonZeroU64::new(*cost) else {
                    return false;
                };
                let mut budget = Budget::new(*steps);
                match spend(&mut budget, cost) {
                    Ok(()) => *steps == 0 || budget.left != steps - cost.get(),
                    Err(_) => *steps >= cost.get() || budget.left != 0,
                }
            })
    }

    #[test]
    fn each_call_that_succeeds_makes_the_budget_smaller() {
        assert_eq!(broken_call(Budget::spend), None);
    }

    #[test]
    fn the_check_finds_each_fault_of_the_gate() {
        let skips_the_decrement: Spend = |budget, cost| match budget.left >= cost.get() {
            true => Ok(()),
            false => budget.spend(cost),
        };
        let wraps_below_zero: Spend = |budget, cost| {
            budget.left = budget.left.wrapping_sub(cost.get());
            Ok(())
        };
        let keeps_the_rest: Spend = |budget, cost| {
            let left = budget.left;
            budget.spend(cost).inspect_err(|_| budget.left = left)
        };
        assert_eq!(broken_call(skips_the_decrement), Some((1, 1)));
        assert_eq!(broken_call(wraps_below_zero), Some((0, 1)));
        assert_eq!(broken_call(keeps_the_rest), Some((1, 2)));
    }

    #[test]
    fn a_meter_counts_to_the_largest_number() {
        let meter = Meter::new(usize::MAX, Limit::LiveBytes);
        assert_eq!(meter.keep(usize::MAX), Ok(()));
        assert_eq!(meter.keep(1), Err(Halt::Limit(Limit::LiveBytes)));
        assert_eq!(meter.used(), usize::MAX);
        meter.release(usize::MAX);
        assert_eq!(meter.used(), 0);
    }

    #[test]
    fn a_growing_vector_pays_for_its_old_and_its_new_memory() {
        let grown = |limit| {
            let mut items = MeteredVec::new(&Meter::new(limit, Limit::LiveBytes));
            items.grow_to(4, || 0_u8)?;
            items.push(0)?;
            Ok(items.lease.meter.used())
        };
        assert_eq!(grown(4 + 8), Ok(8));
        assert_eq!(grown(4 + 7), Err(Halt::Limit(Limit::LiveBytes)));
    }
}

#[cfg(kani)]
mod proofs {
    use super::*;

    #[kani::proof]
    fn each_call_of_spend_takes_the_exact_cost_or_the_rest() {
        let steps: u64 = kani::any();
        let cost: NonZeroU64 = kani::any();
        let mut budget = Budget::new(steps);
        match budget.spend(cost) {
            Ok(()) => {
                assert!(steps >= cost.get() && budget.left == steps - cost.get());
            }
            Err(halt) => {
                assert!(steps < cost.get() && budget.left == 0);
                assert!(halt == Halt::Limit(Limit::Steps));
            }
        }
    }

    #[kani::proof]
    fn a_meter_never_counts_more_than_its_limit() {
        let limit: usize = kani::any();
        let meter = Meter::new(limit, Limit::LiveBytes);
        let (kept, leased): (usize, usize) = (kani::any(), kani::any());
        let kept = match meter.keep(kept) {
            Ok(()) => kept,
            Err(_) => {
                assert!(kept > limit);
                0
            }
        };
        assert!(meter.used() == kept && kept <= limit);
        match meter.lease(leased) {
            Ok(lease) => {
                assert!(meter.used() - kept == leased && meter.used() <= limit);
                drop(lease);
            }
            Err(halt) => {
                assert!(leased > limit - kept);
                assert!(halt == Halt::Limit(Limit::LiveBytes));
            }
        }
        assert!(meter.used() == kept);
    }

    #[kani::proof]
    #[kani::unwind(4)]
    fn a_vector_pays_for_its_capacity() {
        let limit: usize = kani::any();
        let meter = Meter::new(limit, Limit::LiveBytes);
        let mut items = MeteredVec::new(&meter);
        for _ in 0..3 {
            let added = match kani::any() {
                true => items.push(0_u32),
                false => items.extend_from_slice(&[0; 2]),
            };
            assert!(meter.used() == items.items.capacity() * size_of::<u32>());
            assert!(meter.used() <= limit);
            if added.is_err() {
                break;
            }
        }
        drop(items);
        assert!(meter.used() == 0);
    }
}
