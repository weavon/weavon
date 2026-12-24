//! A stable sort with one shared copy of the sort code in the binary.
//!
//! The standard `sort_by` makes one copy of its algorithm, of 1 KB to 3 KB,
//! for each element type and each comparison. [`sort_by`] sorts a list of
//! indices with one function that is not generic, and gives the same result.
//! `weavon_ast::SortCold` does the same, but this crate has no dependencies.

use std::cmp::Ordering;

/// Sorts the slice stably, as the standard `sort_by` does.
pub(crate) fn sort_by<T>(items: &mut [T], compare: impl Fn(&T, &T) -> Ordering) {
    let mut sources = {
        let items = &*items;
        sorted_indices(items.len(), &|a, b| compare(&items[a], &items[b]))
    };
    for start in 0..items.len() {
        let mut place = start;
        loop {
            let source = std::mem::replace(&mut sources[place], place);
            if source == start {
                break;
            }
            items.swap(place, source);
            place = source;
        }
    }
}

type Compare<'a> = &'a dyn Fn(usize, usize) -> Ordering;

fn sorted_indices(len: usize, compare: Compare<'_>) -> Vec<usize> {
    let mut order: Vec<usize> = (0..len).collect();
    merge_sort(&mut order, &mut Vec::new(), compare);
    order
}

fn merge_sort(order: &mut [usize], left: &mut Vec<usize>, compare: Compare<'_>) {
    let middle = order.len() / 2;
    if middle == 0 {
        return;
    }
    let (a, b) = order.split_at_mut(middle);
    merge_sort(a, left, compare);
    merge_sort(b, left, compare);
    if compare(a[middle - 1], b[0]).is_le() {
        return;
    }
    left.clear();
    left.extend_from_slice(a);
    let mut right = middle;
    let mut to = 0;
    for &index in left.iter() {
        while right < order.len() && compare(order[right], index).is_lt() {
            order[to] = order[right];
            to += 1;
            right += 1;
        }
        order[to] = index;
        to += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::sort_by;

    #[test]
    fn gives_the_result_of_the_standard_stable_sort() {
        let mut seed = 0x2545_f491_4f6c_dd1d_u64;
        for len in 0..200 {
            let mut items: Vec<(u64, String)> = (0..len)
                .map(|place| {
                    seed ^= seed << 13;
                    seed ^= seed >> 7;
                    seed ^= seed << 17;
                    (seed % 7, place.to_string())
                })
                .collect();
            let mut expected = items.clone();
            expected.sort_by_key(|item| item.0);
            sort_by(&mut items, |a, b| a.0.cmp(&b.0));
            assert_eq!(items, expected);
        }
    }
}
