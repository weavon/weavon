//! A stable sort that keeps one shared copy of the sort code in the binary.
//!
//! The standard `sort_by` makes one copy of the sort algorithm for each
//! element type and each closure. A binary with 100 call sites contains 100
//! copies of 1 KB to 3 KB each. The methods of [`SortCold`] sort a list of
//! indices with one non-generic function, and then move the elements to their
//! new positions. Only the comparison and swap depend on the element type.
//!
//! The result is the same as the result of the stable standard sort. Each
//! comparison is a dynamic call, so use these methods on cold paths only, not
//! in the hot loops of a reader or a writer.

use crate::slicing::SliceExt as _;
use std::cmp::Ordering;

/// Stable sort methods that share one copy of the sort code. See the
/// [module documentation](self).
pub trait SortCold<T> {
    /// Sorts the slice stably with a comparison function, as `sort_by` does.
    fn sort_cold_by<F: FnMut(&T, &T) -> Ordering>(&mut self, compare: F);

    /// Sorts the slice stably with a key function, as `sort_by_key` does.
    fn sort_cold_by_key<K: Ord, F: FnMut(&T) -> K>(&mut self, key: F);

    /// Sorts the slice stably, as `sort` does.
    fn sort_cold(&mut self)
    where
        T: Ord;
}

impl<T> SortCold<T> for [T] {
    #[inline]
    fn sort_cold_by<F: FnMut(&T, &T) -> Ordering>(&mut self, compare: F) {
        sort_indices(
            self.len(),
            &mut Slice {
                values: self,
                compare,
            },
        );
    }

    #[inline]
    fn sort_cold_by_key<K: Ord, F: FnMut(&T) -> K>(&mut self, mut key: F) {
        self.sort_cold_by(|a, b| key(a).cmp(&key(b)));
    }

    #[inline]
    fn sort_cold(&mut self)
    where
        T: Ord,
    {
        self.sort_cold_by(T::cmp);
    }
}

trait Items {
    fn compare(&mut self, a: usize, b: usize) -> Ordering;
    fn swap(&mut self, a: usize, b: usize);
}

struct Slice<'a, T, F> {
    values: &'a mut [T],
    compare: F,
}

impl<T, F: FnMut(&T, &T) -> Ordering> Items for Slice<'_, T, F> {
    fn compare(&mut self, a: usize, b: usize) -> Ordering {
        let (a, b) = pair(self.values, a, b);
        (self.compare)(a, b)
    }

    fn swap(&mut self, a: usize, b: usize) {
        self.values.swap(a, b);
    }
}

/// Item types of one size share one copy of this function.
#[inline(never)]
fn pair<T>(values: &[T], a: usize, b: usize) -> (&T, &T) {
    (values.at(a), values.at(b))
}

#[inline(never)]
fn sort_indices(len: usize, items: &mut dyn Items) {
    if len < 2 {
        return;
    }
    let mut order: Vec<usize> = (0..len).collect();
    merge_sort(&mut order, &mut Vec::new(), items);
    for start in 0..len {
        let mut position = start;
        loop {
            let source = order.copy_at(position);
            *order.at_mut(position) = position;
            if source == start {
                break;
            }
            items.swap(position, source);
            position = source;
        }
    }
}

fn merge_sort(order: &mut [usize], left: &mut Vec<usize>, items: &mut dyn Items) {
    if order.len() < 2 {
        return;
    }
    let mid = order.len() / 2;
    let (a, b) = order.split_at_mut(mid);
    merge_sort(a, left, items);
    merge_sort(b, left, items);
    if items.compare(a.copy_at(mid - 1), b.copy_at(0)) != Ordering::Greater {
        return;
    }
    left.clear();
    left.extend_from_slice(a);
    let mut right = mid;
    let mut dest = 0;
    for &index in left.iter() {
        while let Some(&next) = order.get(right)
            && items.compare(next, index) == Ordering::Less
        {
            *order.at_mut(dest) = next;
            dest += 1;
            right += 1;
        }
        *order.at_mut(dest) = index;
        dest += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::SortCold;

    #[test]
    fn matches_the_standard_stable_sort() {
        let mut seed = 0x2545_f491_4f6c_dd1d_u64;
        for len in 0..200 {
            let mut items: Vec<(u8, usize)> = (0..len)
                .map(|i| {
                    seed ^= seed << 13;
                    seed ^= seed >> 7;
                    seed ^= seed << 17;
                    ((seed % 7) as u8, i)
                })
                .collect();
            let mut expected = items.clone();
            expected.sort_by_key(|item| item.0);
            items.sort_cold_by_key(|item| item.0);
            assert_eq!(items, expected);
        }
    }

    #[test]
    fn sorts_owned_values() {
        let mut words: Vec<String> = ["pear", "apple", "fig", "apple"]
            .iter()
            .map(|word| word.to_string())
            .collect();
        words.sort_cold();
        assert_eq!(words, ["apple", "apple", "fig", "pear"]);
        words.sort_cold_by(|a, b| b.len().cmp(&a.len()));
        assert_eq!(words, ["apple", "apple", "pear", "fig"]);
    }
}
