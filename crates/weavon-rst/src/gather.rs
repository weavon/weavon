//! A loop with one copy of the closures of its caller.
//!
//! `collect` often has a second copy of the steps of the iterator, for the
//! first item. Use this where the steps are long and the list is short.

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
