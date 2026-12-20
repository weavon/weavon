//! Sorts that keep one copy of the standard sort in the program.
//!
//! `sort_by`, and `collect` into a `BTreeMap` or a `BTreeSet`, add one copy
//! of the sort code for each element type.

use std::cmp::Ordering;

/// Sorts `items` stably, as `sort_by` does.
pub(crate) fn sorted_by<T>(items: Vec<T>, compare: impl Fn(&T, &T) -> Ordering) -> Vec<T> {
    let mut order: Vec<usize> = (0..items.len()).collect();
    sort_positions(&mut order, &|a, b| compare(&items[a], &items[b]));
    let mut items: Vec<Option<T>> = items.into_iter().map(Some).collect();
    order
        .into_iter()
        .filter_map(|at| items[at].take())
        .collect()
}

fn sort_positions(order: &mut [usize], compare: &dyn Fn(usize, usize) -> Ordering) {
    order.sort_by(|&a, &b| compare(a, b));
}

/// Collects `items` into a map or a set with one insert for each item.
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
