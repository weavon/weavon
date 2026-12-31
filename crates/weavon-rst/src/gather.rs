//! A loop with one copy of the closures of its caller.
//!
//! `collect` often has a second copy of the steps of the iterator, for the
//! first item. Use this where the steps are long and the list is short.

pub(crate) trait Gather: Iterator + Sized {
    /// Collects the items with one copy of the steps of the iterator.
    fn gather(self) -> Vec<Self::Item> {
        let mut items = Vec::with_capacity(self.size_hint().0);
        for item in self {
            items.put(item);
        }
        items
    }
}

impl<I: Iterator> Gather for I {}

#[inline(never)]
pub(crate) fn one<T>(item: T) -> Vec<T> {
    vec![item]
}

/// Copies a finished list with more than eight spare slots to a block of
/// memory without spare capacity. A shrink in place of a small list can keep
/// its block.
#[inline(never)]
pub(crate) fn exact<T>(mut items: Vec<T>) -> Vec<T> {
    if items.capacity() - items.len() <= 8 {
        return items;
    }
    let mut exact = Vec::with_capacity(items.len());
    exact.append(&mut items);
    exact
}

pub(crate) trait Put<T> {
    fn put(&mut self, item: T);

    fn put_all(&mut self, items: impl IntoIterator<Item = T>);
}

impl<T> Put<T> for Vec<T> {
    #[inline(never)]
    fn put(&mut self, item: T) {
        self.push(item);
    }

    fn put_all(&mut self, items: impl IntoIterator<Item = T>) {
        for item in items {
            self.put(item);
        }
    }
}
