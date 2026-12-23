use weavon_core::{Context, Error};

use crate::BoxError;

const STEPS_BETWEEN_DEADLINE_CHECKS: usize = 4096;

/// The work that is left for one book. One step is about the time to read one
/// byte.
pub(super) struct Work<'a> {
    context: &'a Context,
    left: usize,
    unchecked: usize,
}

pub(super) enum Stop {
    /// The check of the page ends without an error.
    Limit,
    Error(BoxError),
}

impl From<Error> for Stop {
    fn from(error: Error) -> Self {
        Self::Error(error.into())
    }
}

impl<'a> Work<'a> {
    pub(super) fn new(context: &'a Context, steps: usize) -> Self {
        Self {
            context,
            left: steps,
            unchecked: 0,
        }
    }

    pub(super) fn take(&mut self, steps: usize) -> Result<(), Stop> {
        self.unchecked = self.unchecked.saturating_add(steps);
        if self.unchecked >= STEPS_BETWEEN_DEADLINE_CHECKS {
            self.unchecked = 0;
            self.context.check_deadline()?;
        }
        match self.left.checked_sub(steps) {
            Some(left) => {
                self.left = left;
                Ok(())
            }
            None => {
                self.left = 0;
                Err(Stop::Limit)
            }
        }
    }

    /// Ends the check of one page. A deadline has priority over a limit.
    pub(super) fn end_page(&self, result: Result<(), Stop>) -> Result<(), BoxError> {
        if let Err(Stop::Error(error)) = result {
            return Err(error);
        }
        Ok(self.context.check_deadline()?)
    }
}
