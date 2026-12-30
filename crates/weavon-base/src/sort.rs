//! Type-erased sorting helpers with one shared copy of the sort algorithm.

use alloc::vec::Vec;
use core::cmp::Ordering;
use core::mem;

trait Items {
    fn compare(&mut self, a: usize, b: usize) -> Ordering;
    fn swap(&mut self, a: usize, b: usize);
}

struct SliceItems<'a, T, F> {
    values: &'a mut [T],
    compare: F,
}

impl<T, F: FnMut(&T, &T) -> Ordering> Items for SliceItems<'_, T, F> {
    fn compare(&mut self, a: usize, b: usize) -> Ordering {
        (self.compare)(&self.values[a], &self.values[b])
    }

    fn swap(&mut self, a: usize, b: usize) {
        self.values.swap(a, b);
    }
}

fn merge_sort(
    order: &mut [usize],
    left: &mut Vec<usize>,
    cmp: &mut dyn FnMut(usize, usize) -> Ordering,
) {
    if order.len() < 2 {
        return;
    }
    let mid = order.len() / 2;
    let (a, b) = order.split_at_mut(mid);
    merge_sort(a, left, cmp);
    merge_sort(b, left, cmp);
    if cmp(a[mid - 1], b[0]) != Ordering::Greater {
        return;
    }
    left.clear();
    left.extend_from_slice(a);
    let mut right = mid;
    let mut dest = 0;
    for &index in left.iter() {
        while let Some(&next) = order.get(right)
            && cmp(next, index) == Ordering::Less
        {
            order[dest] = next;
            dest += 1;
            right += 1;
        }
        order[dest] = index;
        dest += 1;
    }
}

#[inline(never)]
fn sift_down(mut root: usize, end: usize, items: &mut dyn Items) {
    loop {
        let left = root * 2 + 1;
        if left >= end {
            return;
        }
        let right = left + 1;
        let child = if right < end && items.compare(left, right) == Ordering::Less {
            right
        } else {
            left
        };
        if items.compare(root, child) != Ordering::Less {
            return;
        }
        items.swap(root, child);
        root = child;
    }
}

#[inline(never)]
fn heapsort_items(len: usize, items: &mut dyn Items) {
    if len < 2 {
        return;
    }
    let mut start = len / 2;
    while start > 0 {
        start -= 1;
        sift_down(start, len, items);
    }
    let mut end = len;
    while end > 1 {
        end -= 1;
        items.swap(0, end);
        sift_down(0, end, items);
    }
}

/// Returns the indices `0..len` ordered stably by `cmp`.
#[inline(never)]
#[must_use]
pub fn sorted_indices(len: usize, mut cmp: &mut dyn FnMut(usize, usize) -> Ordering) -> Vec<usize> {
    let mut order: Vec<usize> = (0..len).collect();
    merge_sort(&mut order, &mut Vec::new(), &mut cmp);
    order
}

/// Applies a source-index permutation in place so each slot `i` receives the
/// item that originally lived at `sources[i]`.
pub fn apply_permutation<T>(items: &mut [T], mut sources: Vec<usize>) {
    for start in 0..items.len() {
        let mut place = start;
        loop {
            let source = mem::replace(&mut sources[place], place);
            if source == start {
                break;
            }
            items.swap(place, source);
            place = source;
        }
    }
}

/// Sorts `items` stably with `cmp` using the shared index sort.
pub fn sort_by<T>(items: &mut [T], mut cmp: impl FnMut(&T, &T) -> Ordering) {
    if items.len() < 2 {
        return;
    }
    let sources = {
        let items = &*items;
        let mut by_index = |a: usize, b: usize| cmp(&items[a], &items[b]);
        sorted_indices(items.len(), &mut by_index)
    };
    apply_permutation(items, sources);
}

/// Sorts `items` stably by `key` using the shared index sort.
pub fn sort_by_key<T, K: Ord>(items: &mut [T], mut key: impl FnMut(&T) -> K) {
    sort_by(items, |a, b| key(a).cmp(&key(b)));
}

/// Sorts `items` stably by natural order using the shared index sort.
pub fn sort<T: Ord>(items: &mut [T]) {
    sort_by(items, Ord::cmp);
}

/// Sorts `items` in place with `cmp` without heap allocation or per-type sort
/// monomorphization.
pub fn sort_unstable_by<T>(items: &mut [T], compare: impl FnMut(&T, &T) -> Ordering) {
    heapsort_items(
        items.len(),
        &mut SliceItems {
            values: items,
            compare,
        },
    );
}

/// Sorts `items` in place by `key` without heap allocation or per-type sort
/// monomorphization.
pub fn sort_unstable_by_key<T, K: Ord>(items: &mut [T], mut key: impl FnMut(&T) -> K) {
    sort_unstable_by(items, |a, b| key(a).cmp(&key(b)));
}

/// Sorts `items` in place by natural order without heap allocation or per-type
/// sort monomorphization.
pub fn sort_unstable<T: Ord>(items: &mut [T]) {
    sort_unstable_by(items, Ord::cmp);
}

/// Sorts a `usize` slice in place without extra allocation or per-closure
/// monomorphization.
#[inline(never)]
pub fn sort_usize_by(slice: &mut [usize], cmp: &dyn Fn(usize, usize) -> Ordering) {
    sort_unstable_by(slice, |&a, &b| cmp(a, b));
}

/// Partitions a `usize` slice around `index` without extra allocation or
/// per-closure monomorphization.
#[inline(never)]
pub fn select_nth_usize_by(
    slice: &mut [usize],
    index: usize,
    cmp: &dyn Fn(usize, usize) -> Ordering,
) {
    let _ = slice.select_nth_unstable_by(index, |&a, &b| cmp(a, b));
}

/// Sorts a `(u64, usize)` slice in place without extra allocation or
/// per-closure monomorphization.
#[inline(never)]
pub fn sort_u64_usize_by(
    slice: &mut [(u64, usize)],
    cmp: &dyn Fn((u64, usize), (u64, usize)) -> Ordering,
) {
    sort_unstable_by(slice, |&a, &b| cmp(a, b));
}

#[cfg(test)]
mod tests {
    use super::{select_nth_usize_by, sort_by, sort_unstable, sort_unstable_by, sort_usize_by};
    use alloc::vec::Vec;

    #[test]
    fn sort_by_matches_stable_slice_sort() {
        let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
        for len in [0usize, 1, 2, 3, 17, 128] {
            let mut items: Vec<(u8, usize)> = (0..len)
                .map(|i| {
                    seed ^= seed << 13;
                    seed ^= seed >> 7;
                    seed ^= seed << 17;
                    ((seed % 7) as u8, i)
                })
                .collect();
            let mut expected = items.clone();
            expected.sort_by_key(|a| a.0);
            sort_by(&mut items, |a, b| a.0.cmp(&b.0));
            assert_eq!(items, expected);
        }
    }

    #[test]
    fn sort_unstable_matches_slice_sort() {
        let mut seed = 0x2545_f491_4f6c_dd1d_u64;
        for len in [0usize, 1, 2, 3, 7, 32, 129] {
            let mut items: Vec<u32> = (0..len)
                .map(|_| {
                    seed ^= seed << 13;
                    seed ^= seed >> 7;
                    seed ^= seed << 17;
                    (seed % 29) as u32
                })
                .collect();
            let mut expected = items.clone();
            expected.sort_unstable();
            sort_unstable(&mut items);
            assert_eq!(items, expected);
            let mut desc = items.clone();
            sort_unstable_by(&mut desc, |a, b| b.cmp(a));
            expected.reverse();
            assert_eq!(desc, expected);
        }
    }

    #[test]
    fn usize_helpers_order_correctly() {
        let mut data = [5usize, 2, 9, 1, 5, 6];
        sort_usize_by(&mut data, &|a, b| b.cmp(&a));
        assert_eq!(data, [9, 6, 5, 5, 2, 1]);
        let mut part = [5usize, 2, 9, 1, 5, 6];
        select_nth_usize_by(&mut part, 3, &|a, b| a.cmp(&b));
        assert_eq!(part[3], 5);
    }
}
