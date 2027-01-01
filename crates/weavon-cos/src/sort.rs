//! The standard `sort_by`, and `collect` into a `BTreeMap` or a `BTreeSet`,
//! add one copy of the sort code for each element type and each closure.

use std::cmp::Ordering;

use weavon_core::{SortCold as _, SortColdFn as _};

pub(crate) fn sorted_by<T>(mut items: Vec<T>, compare: fn(&T, &T) -> Ordering) -> Vec<T> {
    items.sort_cold_fn(compare);
    items
}

pub(crate) fn sorted_by_closure<T>(
    mut items: Vec<T>,
    compare: impl FnMut(&T, &T) -> Ordering,
) -> Vec<T> {
    items.sort_cold_by(compare);
    items
}

pub(crate) fn insert_all<T, C: Default + Extend<T>>(items: impl IntoIterator<Item = T>) -> C {
    let mut out = C::default();
    out.extend(items);
    out
}

#[cfg(test)]
mod tests {
    use super::sorted_by;

    #[test]
    fn equal_items_keep_their_order() {
        let words = ["bb", "a", "cc", "d", "ee", "f", ""]
            .map(String::from)
            .to_vec();
        let sorted = sorted_by(words, |a, b| a.len().cmp(&b.len()));
        assert_eq!(sorted, ["", "a", "d", "f", "bb", "cc", "ee"]);
    }
}
