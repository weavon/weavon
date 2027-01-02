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

/// Stable sort method taking a stateless comparison function pointer.
#[doc(hidden)]
pub trait SortColdFn<T> {
    /// Sorts the slice stably with a stateless comparison function pointer.
    fn sort_cold_fn(&mut self, compare: fn(&T, &T) -> Ordering);
}

impl<T> SortColdFn<T> for [T] {
    #[inline]
    fn sort_cold_fn(&mut self, compare: fn(&T, &T) -> Ordering) {
        sort_by_fn(self, std::hint::black_box(compare));
    }
}

impl<T> SortCold<T> for [T] {
    #[inline]
    fn sort_cold_by<F: FnMut(&T, &T) -> Ordering>(&mut self, mut compare: F) {
        sort_slice(self, &mut compare);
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
        sort_by_fn(self, std::hint::black_box(T::cmp));
    }
}

/// Sorts `values` stably with a stateless comparison function pointer without
/// emitting per-closure or per-type trait-object vtables.
#[inline(never)]
pub fn sort_by_fn<T>(values: &mut [T], compare: fn(&T, &T) -> Ordering) {
    let mut state = MergeSort::new(values.len());
    let mut less = false;
    while let Some((a, b)) = state.step(less) {
        let (x, y) = pair(values, a, b);
        less = compare(x, y) == Ordering::Less;
    }
    apply_swaps(values, &mut state);
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Idle,
    CheckSorted,
    Merge,
    Done,
}

struct MergeSort {
    order: Vec<usize>,
    left: Vec<usize>,
    width: usize,
    base: usize,
    mid: usize,
    end: usize,
    left_i: usize,
    right_i: usize,
    dest: usize,
    phase: Phase,
    swap_start: usize,
    swap_pos: usize,
}

impl MergeSort {
    #[inline(never)]
    fn new(len: usize) -> Self {
        let (order, phase) = if len < 2 {
            (Vec::new(), Phase::Done)
        } else {
            ((0..len).collect(), Phase::Idle)
        };
        Self {
            order,
            left: Vec::new(),
            width: 1,
            base: 0,
            mid: 0,
            end: 0,
            left_i: 0,
            right_i: 0,
            dest: 0,
            phase,
            swap_start: 0,
            swap_pos: 0,
        }
    }

    #[inline(never)]
    fn step(&mut self, less: bool) -> Option<(usize, usize)> {
        match self.phase {
            Phase::Idle => {}
            Phase::CheckSorted => {
                if less {
                    self.left.clear();
                    self.left
                        .extend_from_slice(self.order.at(self.base..self.mid));
                    self.left_i = 0;
                    self.right_i = self.mid;
                    self.dest = self.base;
                    self.phase = Phase::Merge;
                    return Some((
                        self.order.copy_at(self.right_i),
                        self.left.copy_at(self.left_i),
                    ));
                }
                self.base = self.base.saturating_add(self.width.saturating_mul(2));
                self.phase = Phase::Idle;
            }
            Phase::Merge => {
                if less {
                    let next = self.order.copy_at(self.right_i);
                    *self.order.at_mut(self.dest) = next;
                    self.right_i += 1;
                } else {
                    let next = self.left.copy_at(self.left_i);
                    *self.order.at_mut(self.dest) = next;
                    self.left_i += 1;
                }
                self.dest += 1;
                if self.left_i < self.left.len() && self.right_i < self.end {
                    return Some((
                        self.order.copy_at(self.right_i),
                        self.left.copy_at(self.left_i),
                    ));
                }
                let rem = self.left.len() - self.left_i;
                if rem > 0 {
                    self.order
                        .at_mut(self.dest..self.dest + rem)
                        .copy_from_slice(self.left.at(self.left_i..));
                }
                self.base = self.base.saturating_add(self.width.saturating_mul(2));
                self.phase = Phase::Idle;
            }
            Phase::Done => return None,
        }
        let n = self.order.len();
        if self.base.saturating_add(self.width) >= n {
            self.width = self.width.saturating_mul(2);
            if self.width >= n {
                self.phase = Phase::Done;
                return None;
            }
            self.base = 0;
        }
        self.mid = self.base + self.width;
        self.end = self.mid.saturating_add(self.width).min(n);
        self.phase = Phase::CheckSorted;
        Some((
            self.order.copy_at(self.mid),
            self.order.copy_at(self.mid - 1),
        ))
    }

    #[inline(never)]
    fn next_swap(&mut self) -> Option<(usize, usize)> {
        while self.swap_start < self.order.len() {
            let pos = self.swap_pos;
            let source = self.order.copy_at(pos);
            *self.order.at_mut(pos) = pos;
            if source == self.swap_start {
                self.swap_start += 1;
                self.swap_pos = self.swap_start;
                continue;
            }
            self.swap_pos = source;
            return Some((pos, source));
        }
        None
    }
}

impl Drop for MergeSort {
    #[inline(never)]
    fn drop(&mut self) {
        self.order = Vec::new();
        self.left = Vec::new();
    }
}

trait Cmp<T> {
    fn cmp(&mut self, a: &T, b: &T) -> Ordering;
}

impl<T, F: FnMut(&T, &T) -> Ordering> Cmp<T> for F {
    fn cmp(&mut self, a: &T, b: &T) -> Ordering {
        self(a, b)
    }
}

#[inline(never)]
fn sort_slice<T>(values: &mut [T], compare: &mut dyn Cmp<T>) {
    let mut state = MergeSort::new(values.len());
    let mut less = false;
    while let Some((a, b)) = state.step(less) {
        let (x, y) = pair(values, a, b);
        less = compare.cmp(x, y) == Ordering::Less;
    }
    apply_swaps(values, &mut state);
}

/// Item types of one size and alignment share one copy of this function.
#[inline(never)]
fn apply_swaps<T>(values: &mut [T], state: &mut MergeSort) {
    while let Some((a, b)) = state.next_swap() {
        values.swap(a, b);
    }
}

/// Item types of one size share one copy of this function.
#[inline(never)]
fn pair<T>(values: &[T], a: usize, b: usize) -> (&T, &T) {
    (values.at(a), values.at(b))
}

#[cfg(test)]
mod tests {
    use super::SortCold;

    #[test]
    fn matches_the_standard_stable_sort() {
        use super::SortColdFn as _;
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
            let mut by_fn = items.clone();
            expected.sort_by_key(|item| item.0);
            items.sort_cold_by_key(|item| item.0);
            by_fn.sort_cold_fn(|a, b| a.0.cmp(&b.0));
            assert_eq!(items, expected);
            assert_eq!(by_fn, expected);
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
