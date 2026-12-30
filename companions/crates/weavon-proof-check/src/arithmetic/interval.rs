use crate::{Error, R};

/// A nonempty closed range of integers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Interval {
    first: i128,
    last: i128,
}

impl Interval {
    pub fn new(first: i128, last: i128) -> R<Self> {
        if first > last {
            return Err(Error::Range);
        }
        Ok(Self { first, last })
    }
    pub fn first(self) -> i128 {
        self.first
    }
    pub fn last(self) -> i128 {
        self.last
    }
    pub fn contains(self, n: i128) -> bool {
        self.first <= n && n <= self.last
    }
    pub fn covers(self, rhs: Self) -> bool {
        self.first <= rhs.first && rhs.last <= self.last
    }
    pub fn overlaps(self, rhs: Self) -> bool {
        self.first <= rhs.last && rhs.first <= self.last
    }
}
