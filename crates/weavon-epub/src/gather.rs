//! Loops with one copy of the closures of their caller.
//!
//! For an iterator without an exact length, `collect` has one copy of the
//! steps for the first item and one copy for the others. `retain` has
//! two copies of its test.

use weavon_ast::slicing::SliceExt as _;

pub(crate) trait Gather: Iterator + Sized {
    /// Collects the items with one copy of the steps of the iterator.
    fn gather(self) -> Vec<Self::Item> {
        let mut items = Vec::with_capacity(self.size_hint().0);
        for item in self {
            items.push(item);
        }
        items
    }
}

impl<I: Iterator> Gather for I {}

pub(crate) trait Keep<T> {
    /// Keeps the items that pass the test, in order.
    fn keep(&mut self, test: impl FnMut(&T) -> bool);
}

impl<T> Keep<T> for Vec<T> {
    fn keep(&mut self, mut test: impl FnMut(&T) -> bool) {
        let mut kept = 0;
        for at in 0..self.len() {
            if test(self.at(at)) {
                if kept < at {
                    self.swap(kept, at);
                }
                kept += 1;
            }
        }
        self.truncate(kept);
    }
}
