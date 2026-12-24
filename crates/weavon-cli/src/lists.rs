//! Lists from iterators, with little code at each call.

pub(crate) trait CollectVec: Iterator + Sized {
    /// As `collect`, with one copy of the iterator step in the program.
    /// `collect` into a `Vec` holds the step two times, and an allocation for
    /// the first items.
    fn collect_vec(self) -> Vec<Self::Item> {
        let mut items = Vec::new();
        for item in self {
            items.push(item);
        }
        items
    }
}

impl<I: Iterator> CollectVec for I {}
