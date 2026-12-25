//! Loops with one copy of the closures of their caller.
//!
//! For an iterator without an exact length, `collect` has one copy of the
//! steps for the first item and one copy for the others.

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
