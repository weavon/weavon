use weavon_core::{Context, Error};

use crate::BoxError;

const STEPS_BETWEEN_DEADLINE_CHECKS: usize = 4096;

pub(super) struct Work<'a> {
    context: &'a Context,
    left: usize,
    unchecked: usize,
}

pub(super) enum Stop {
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
        self.count(steps)?;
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

    /// Checks the deadline in a long part whose steps [`Self::take`] counted.
    pub(super) fn step(&mut self) -> Result<(), Stop> {
        self.count(1)
    }

    fn count(&mut self, steps: usize) -> Result<(), Stop> {
        self.unchecked = self.unchecked.saturating_add(steps);
        if self.unchecked >= STEPS_BETWEEN_DEADLINE_CHECKS {
            self.unchecked = 0;
            self.context.check_deadline()?;
        }
        Ok(())
    }

    pub(super) fn end_page(&self, result: Result<(), Stop>) -> Result<(), BoxError> {
        if let Err(Stop::Error(error)) = result {
            return Err(error);
        }
        Ok(self.context.check_deadline()?)
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;

    #[test]
    fn work_stops_at_the_deadline_and_at_its_limit() {
        let mut context = Context::pure();
        let mut work = Work::new(&context, 10_000);
        assert!(work.take(10_000).is_ok());
        assert!(matches!(work.take(1), Err(Stop::Limit)));

        context.set_deadline(Some(Instant::now()));
        let mut work = Work::new(&context, usize::MAX);
        let result = (0..STEPS_BETWEEN_DEADLINE_CHECKS).try_for_each(|_| work.take(1));
        assert!(matches!(result, Err(Stop::Error(_))));
    }
}
