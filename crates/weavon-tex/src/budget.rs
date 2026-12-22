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
    /// character or one word of a token list. The default is sufficient for a
    /// document, but not for the source of the LaTeX kernel, which takes
    /// approximately 654,000,000 steps.
    pub steps: u64,
    /// The largest nesting depth of expansions that wait for a different
    /// expansion, for example `\csname` in `\csname`.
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
    /// The largest number of control sequence names.
    pub names: usize,
    /// The largest size, in bytes, of all macros, token lists, names and open
    /// files together.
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
            steps: 200_000_000,
            nesting: 400,
            input_depth: 10_000,
            pending_tokens: 4_000_000,
            saved_values: 400_000,
            open_blocks: 10_000,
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

    #[cfg_attr(kani, kani::modifies(&self.left))]
    #[cfg_attr(kani, kani::ensures(|result| match result {
        Ok(()) => old(self.left) > 0 && self.left < old(self.left),
        Err(_) => old(self.left) < cost.get() && self.left == 0,
    }))]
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
pub(crate) struct Meter(Rc<Memory>);

#[derive(Debug)]
struct Memory {
    used: Cell<usize>,
    limit: usize,
}

impl Meter {
    pub(crate) fn new(limit: usize) -> Self {
        let used = Cell::new(0);
        Meter(Rc::new(Memory { used, limit }))
    }

    pub(crate) fn keep(&self, bytes: usize) -> Result<(), Halt> {
        let used = self.used().saturating_add(bytes);
        if used > self.0.limit {
            return Err(Halt::Limit(Limit::LiveBytes));
        }
        self.0.used.set(used);
        Ok(())
    }

    pub(crate) fn lease(&self, bytes: usize) -> Result<Lease, Halt> {
        self.keep(bytes)?;
        Ok(Lease {
            meter: self.clone(),
            bytes,
        })
    }

    pub(crate) fn used(&self) -> usize {
        self.0.used.get()
    }
}

#[derive(Debug)]
pub(crate) struct Lease {
    meter: Meter,
    bytes: usize,
}

impl Drop for Lease {
    fn drop(&mut self) {
        self.meter.0.used.set(self.meter.used() - self.bytes);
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
}

#[cfg(kani)]
mod proofs {
    use super::*;

    #[kani::proof_for_contract(Budget::spend)]
    fn spend_keeps_its_contract() {
        let mut budget = Budget::new(kani::any());
        let _ = budget.spend(kani::any());
    }
}
