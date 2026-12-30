//! Shared resource limits and buffers whose growth can fail.

use alloc::vec::Vec;
use core::mem::size_of;
use core::ops::{Deref, DerefMut};

/// The limit of a [`Fuel`] that an operation would pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BudgetError {
    /// The byte limit, or a refusal of the allocator.
    BytesExhausted,
    /// The step limit.
    StepsExhausted,
    /// The depth limit.
    DepthExceeded,
    /// A size that has no `usize`, or a [`Fuel::leave`] with no open container.
    Overflow,
}

/// The limits of the work on one document. Use one budget for each document.
///
/// Bytes count net growth in allocated capacity. A dropped buffer does not
/// restore the budget.
///
/// When a [`BoundedVec`] grows, `GlobalAlloc::realloc` can hold both buffers
/// during the copy. Their combined size can approach twice the initial byte
/// budget. A host that counts physical memory should allow at least twice
/// that budget for buffer storage, plus allocator overhead, or override
/// `realloc` to control the overlap.
#[derive(Debug)]
pub struct Fuel {
    bytes: usize,
    steps: usize,
    depth: usize,
    limit: usize,
}

impl Fuel {
    /// Returns a budget of `bytes`, `steps` and `depth_limit` open containers.
    pub const fn new(bytes: usize, steps: usize, depth_limit: usize) -> Self {
        Self {
            bytes,
            steps,
            depth: 0,
            limit: depth_limit,
        }
    }

    /// Returns the bytes that are left.
    pub const fn bytes_left(&self) -> usize {
        self.bytes
    }

    /// Returns the steps that are left.
    pub const fn steps_left(&self) -> usize {
        self.steps
    }

    /// Returns the number of open containers.
    pub const fn depth(&self) -> usize {
        self.depth
    }

    /// Charges `bytes` before a reservation. A failed allocator request keeps
    /// the charge.
    pub fn reserve(&mut self, bytes: usize) -> Result<(), BudgetError> {
        self.bytes = self
            .bytes
            .checked_sub(bytes)
            .ok_or(BudgetError::BytesExhausted)?;
        Ok(())
    }

    /// Charges `count` steps.
    pub fn step(&mut self, count: usize) -> Result<(), BudgetError> {
        self.steps = self
            .steps
            .checked_sub(count)
            .ok_or(BudgetError::StepsExhausted)?;
        Ok(())
    }

    pub(crate) fn check_depth(&self, additional: usize) -> Result<(), BudgetError> {
        if additional > self.limit - self.depth {
            return Err(BudgetError::DepthExceeded);
        }
        Ok(())
    }

    pub(crate) fn sort_unique<T>(
        &mut self,
        items: &mut [T],
        key: impl Fn(&T) -> &str,
    ) -> Result<bool, BudgetError> {
        let len = items.len();
        if len < 2 {
            return Ok(true);
        }
        let rounds = len.ilog2() as usize + 1;
        for item in items.iter() {
            self.step(
                key(item)
                    .len()
                    .max(1)
                    .checked_mul(rounds)
                    .ok_or(BudgetError::Overflow)?,
            )?;
        }
        fn sift_down<T>(items: &mut [T], mut root: usize, end: usize, key: &impl Fn(&T) -> &str) {
            loop {
                let left = 2 * root + 1;
                if left >= end {
                    break;
                }
                let mut best = if key(&items[left]) > key(&items[root]) {
                    left
                } else {
                    root
                };
                if left + 1 < end && key(&items[left + 1]) > key(&items[best]) {
                    best = left + 1;
                }
                if best == root {
                    break;
                }
                items.swap(root, best);
                root = best;
            }
        }
        for start in (0..len / 2).rev() {
            sift_down(items, start, len, &key);
        }
        for end in (1..len).rev() {
            items.swap(0, end);
            sift_down(items, 0, end, &key);
        }
        Ok(items.windows(2).all(|w| key(&w[0]) != key(&w[1])))
    }

    /// Opens a container.
    pub fn enter(&mut self) -> Result<(), BudgetError> {
        self.check_depth(1)?;
        self.depth += 1;
        Ok(())
    }

    /// Closes a container.
    pub fn leave(&mut self) -> Result<(), BudgetError> {
        self.depth = self.depth.checked_sub(1).ok_or(BudgetError::Overflow)?;
        Ok(())
    }
}

#[inline(never)]
fn reserve_charge(
    len: usize,
    old: usize,
    additional: usize,
    width: usize,
    fuel: &mut Fuel,
) -> Result<bool, BudgetError> {
    let needed = len.checked_add(additional).ok_or(BudgetError::Overflow)?;
    if needed <= old {
        return Ok(false);
    }
    let total = needed.checked_mul(width).ok_or(BudgetError::Overflow)?;
    if total > isize::MAX as usize {
        return Err(BudgetError::Overflow);
    }
    fuel.reserve(total - old * width)?;
    Ok(true)
}

#[inline(never)]
fn grow_additional(
    len: usize,
    cap: usize,
    additional: usize,
    width: usize,
    bytes_left: usize,
) -> Result<usize, BudgetError> {
    let needed = len.checked_add(additional).ok_or(BudgetError::Overflow)?;
    if needed <= cap {
        return Ok(0);
    }
    let step = width.max(1);
    let max = cap
        .saturating_add(bytes_left / step)
        .min(isize::MAX as usize / step);
    let target = cap.saturating_mul(2).min(max).max(needed);
    Ok(target - len)
}

/// Reserves space for `additional` items, and charges the capacity increase
/// before the allocator sees the request.
pub fn try_reserve_exact<T>(
    v: &mut Vec<T>,
    additional: usize,
    fuel: &mut Fuel,
) -> Result<(), BudgetError> {
    if !reserve_charge(v.len(), v.capacity(), additional, size_of::<T>(), fuel)? {
        return Ok(());
    }
    if core::alloc::Layout::array::<T>(v.len() + additional).is_err() {
        return Err(BudgetError::Overflow);
    }
    v.try_reserve_exact(additional)
        .map_err(|_| BudgetError::BytesExhausted)
}

pub use try_reserve_exact as reserve_bounded;

/// Returns `len` zero bytes, charged to `fuel`.
pub fn alloc_zeroed_bounded(len: usize, fuel: &mut Fuel) -> Result<Vec<u8>, BudgetError> {
    let mut data = BoundedBuf::new();
    data.extend_zeroed(len, fuel)?;
    Ok(data.into_vec())
}

/// A vector that needs a budget for each operation that can grow its storage.
///
/// Pass the same [`Fuel`] to each operation. It charges net capacity growth.
/// [`Fuel`] tells the peak memory during a reallocation. The conversion to a
/// `Vec` ends this check.
#[derive(Debug, PartialEq, Eq)]
pub struct BoundedVec<T>(Vec<T>);

/// A [`BoundedVec`] of bytes.
pub type BoundedBuf = BoundedVec<u8>;

impl<T> Default for BoundedVec<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> BoundedVec<T> {
    /// Returns an empty vector.
    pub const fn new() -> Self {
        Self(Vec::new())
    }

    /// Returns the storage.
    pub fn into_vec(self) -> Vec<T> {
        self.0
    }

    /// Returns the number of items that fit with no reallocation.
    pub fn capacity(&self) -> usize {
        self.0.capacity()
    }

    /// Removes the last item and returns it.
    pub fn pop(&mut self) -> Option<T> {
        self.0.pop()
    }

    /// Reserves space for `additional` items.
    pub fn try_reserve_exact(
        &mut self,
        additional: usize,
        fuel: &mut Fuel,
    ) -> Result<(), BudgetError> {
        try_reserve_exact(&mut self.0, additional, fuel)
    }

    fn grow(&mut self, additional: usize, fuel: &mut Fuel) -> Result<(), BudgetError> {
        let more = grow_additional(
            self.len(),
            self.capacity(),
            additional,
            size_of::<T>(),
            fuel.bytes_left(),
        )?;
        if more == 0 {
            return Ok(());
        }
        self.try_reserve_exact(more, fuel)
    }

    /// Adds an item to the end.
    pub fn push(&mut self, item: T, fuel: &mut Fuel) -> Result<(), BudgetError> {
        self.grow(1, fuel)?;
        self.0.push(item);
        Ok(())
    }
}

impl BoundedBuf {
    /// Adds `additional` zero bytes. It reserves the space for all of them first.
    pub fn extend_zeroed(&mut self, additional: usize, fuel: &mut Fuel) -> Result<(), BudgetError> {
        self.grow(additional, fuel)?;
        self.0.resize(self.len() + additional, 0);
        Ok(())
    }
}

impl<T: Copy> BoundedVec<T> {
    /// Adds a copy of `items` to the end.
    pub fn extend_from_slice(&mut self, items: &[T], fuel: &mut Fuel) -> Result<(), BudgetError> {
        self.grow(items.len(), fuel)?;
        self.0.extend_from_slice(items);
        Ok(())
    }
}

impl<T> Deref for BoundedVec<T> {
    type Target = [T];
    fn deref(&self) -> &[T] {
        &self.0
    }
}

impl<T> DerefMut for BoundedVec<T> {
    fn deref_mut(&mut self) -> &mut [T] {
        &mut self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use BudgetError::*;

    #[test]
    fn failed_charges_preserve_the_counters() {
        let mut f = Fuel::new(2, 1, 1);
        assert_eq!(f.step(2), Err(StepsExhausted));
        assert_eq!(f.step(1), Ok(()));
        assert_eq!(f.enter(), Ok(()));
        assert_eq!(f.enter(), Err(DepthExceeded));
        assert_eq!(f.leave(), Ok(()));
        assert_eq!(f.leave(), Err(Overflow));
        assert_eq!(f.reserve(usize::MAX), Err(BytesExhausted));
        assert_eq!(alloc_zeroed_bounded(2, &mut f).as_deref(), Ok(&[0, 0][..]));
        assert_eq!(alloc_zeroed_bounded(1, &mut f), Err(BytesExhausted));
    }

    #[test]
    fn header_sizes_and_element_sizes_are_checked() {
        let mut f = Fuel::new(8192, 0, 0);
        let mut entries = BoundedVec::<u64>::new();
        assert_eq!(entries.try_reserve_exact(usize::MAX, &mut f), Err(Overflow));
        assert_eq!(entries.try_reserve_exact(1025, &mut f), Err(BytesExhausted));
        assert_eq!(entries.try_reserve_exact(1024, &mut f), Ok(()));
        assert_eq!(entries.push(42, &mut f), Ok(()));
        assert_eq!(entries.try_reserve_exact(usize::MAX, &mut f), Err(Overflow));
        assert_eq!(BoundedVec::<()>::new().push((), &mut f), Ok(()));
        assert_eq!(f.bytes_left(), 0);
    }
}
