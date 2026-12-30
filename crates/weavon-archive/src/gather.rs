//! Loops with one copy of the closures of their caller.
//!
//! `collect` often has a second copy of the steps of the iterator, for the
//! first item. `retain` has two copies of its test. Use these where the steps
//! are long and the list is short.

pub trait Gather: Iterator + Sized {
    /// Collects the items with one copy of the steps of the iterator.
    fn gather(self) -> Vec<Self::Item> {
        let mut items = Vec::with_capacity(self.size_hint().0);
        for item in self {
            items.put(item);
        }
        items
    }

    /// Collects the items, or returns `None` when one of them is `None`.
    fn gather_all<T>(self) -> Option<Vec<T>>
    where
        Self: Iterator<Item = Option<T>>,
    {
        let mut items = Vec::with_capacity(self.size_hint().0);
        for item in self {
            items.put(item?);
        }
        Some(items)
    }
}

impl<I: Iterator> Gather for I {}

pub trait Keep<T> {
    /// Keeps the items that pass the test, in order.
    fn keep(&mut self, test: impl FnMut(&T) -> bool);
}

impl<T> Keep<T> for Vec<T> {
    fn keep(&mut self, mut test: impl FnMut(&T) -> bool) {
        let mut kept = 0;
        for at in 0..self.len() {
            if self.get(at).is_some_and(&mut test) {
                if kept < at {
                    self.swap(kept, at);
                }
                kept += 1;
            }
        }
        self.truncate(kept);
    }
}

#[inline(never)]
pub fn one<T>(item: T) -> Vec<T> {
    vec![item]
}

/// Copies a finished list to a block of memory without spare capacity. A
/// shrink in place of a small list can keep its block.
#[inline(never)]
pub fn exact<T>(mut items: Vec<T>) -> Vec<T> {
    if items.capacity() == items.len() {
        return items;
    }
    let mut exact = Vec::with_capacity(items.len());
    exact.append(&mut items);
    exact
}

pub trait Put<T> {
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
