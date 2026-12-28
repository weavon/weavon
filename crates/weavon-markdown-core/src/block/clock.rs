//! The deadline and the cancel token of a parse.

use std::cell::Cell;
use std::time::Instant;

use weavon_core::{CancelToken, Context, Error};

use super::Parser;

/// Tells a scan that borrows the parser when to stop.
pub struct Clock {
    deadline: Option<Instant>,
    cancel: Option<CancelToken>,
    steps: Cell<usize>,
    stopped: Cell<bool>,
}

impl Clock {
    /// Returns `false` after the deadline or a cancel. The first call reads
    /// the time, and after it each 256th call.
    pub fn can_read(&self) -> bool {
        let steps = self.steps.get();
        self.steps.set(steps.wrapping_add(1));
        if steps.is_multiple_of(256) && !self.stopped.get() {
            self.stopped
                .set(stop_reason(self.deadline, self.cancel.as_ref()).is_some());
        }
        !self.stopped.get()
    }

    /// Does the work of `can_read`, but does not wait for the 256th call.
    pub fn can_read_now(&self) -> bool {
        self.steps.set(0);
        self.can_read()
    }
}

impl Parser {
    /// Returns a clock with the deadline and the cancel token of the parser.
    /// Call [`Parser::can_read_now`] after the scan, so that the parser stops too.
    pub fn clock(&self) -> Clock {
        Clock {
            deadline: self.deadline,
            cancel: self.cancel.clone(),
            steps: Cell::new(0),
            stopped: Cell::new(false),
        }
    }

    /// Does the work of `can_read`, but does not wait for the 256th call.
    pub fn can_read_now(&mut self) -> bool {
        self.deadline_steps = 0;
        self.can_read()
    }

    #[cold]
    #[inline(never)]
    pub(super) fn check_deadline_slow(&mut self) {
        if self.deadline_steps.is_multiple_of(256) {
            self.read_error = stop_reason(self.deadline, self.cancel.as_ref());
        }
        self.deadline_steps = self.deadline_steps.wrapping_add(1);
    }
}

fn stop_reason(deadline: Option<Instant>, cancel: Option<&CancelToken>) -> Option<Error> {
    if cancel.is_some_and(CancelToken::is_cancelled) {
        Some(Error::Cancelled)
    } else {
        Context::check_deadline_at(deadline).err()
    }
}
