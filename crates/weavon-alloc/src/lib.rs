//! The counting global allocator of the `weavon` program.
//!
//! [`CountingAllocator`] gives each request to [`System`]. It counts the live
//! heap only after the first call of [`CountingAllocator::limit`], so a
//! process with no memory limit does not count. A process that calls
//! [`arena::open`] and has no limit gets its small blocks from an [`arena`].

#![deny(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

mod lazy_imports;

pub use lazy_imports::lazy_imports;

pub mod arena;
#[cfg(target_os = "macos")]
pub mod macos_acl;

use std::alloc::{GlobalAlloc, Layout, System};
use std::num::NonZeroUsize;
use std::ptr;
use std::sync::atomic::{AtomicIsize, AtomicUsize, Ordering::Relaxed};

/// A global allocator that refuses a request when the live heap would pass
/// its ceiling.
pub struct CountingAllocator {
    ceiling: AtomicUsize,
    net_bytes: AtomicIsize,
    peak: AtomicUsize,
}

impl CountingAllocator {
    /// Returns an allocator that does not count.
    pub const fn new() -> Self {
        Self {
            ceiling: AtomicUsize::new(0),
            net_bytes: AtomicIsize::new(0),
            peak: AtomicUsize::new(0),
        }
    }

    /// Sets the ceiling of the live heap in bytes. The first call starts the
    /// count, and the count does not stop. When the live heap is already
    /// above `ceiling`, each request that adds bytes fails until releases
    /// take the heap below it.
    pub fn limit(&self, ceiling: NonZeroUsize) {
        self.ceiling
            .store(ceiling.get().min(isize::MAX.unsigned_abs()), Relaxed);
    }

    /// Returns the live heap in bytes since the first [`limit`](Self::limit).
    pub fn live(&self) -> usize {
        usize::try_from(self.net_bytes.load(Relaxed)).unwrap_or(0)
    }

    /// Starts a new peak measurement at the current live heap.
    pub fn reset_peak(&self) {
        self.peak.store(self.live(), Relaxed);
    }

    /// Largest live heap reserved since the last reset, including allocations
    /// released between two samples of the watcher.
    pub fn peak(&self) -> usize {
        self.peak.load(Relaxed)
    }

    fn counting(&self) -> bool {
        self.ceiling.load(Relaxed) != 0
    }

    #[inline(always)]
    fn allocate(&self, bytes: usize, system: impl Fn() -> *mut u8) -> *mut u8 {
        if self.counting() {
            self.allocate_counted(bytes, system)
        } else {
            system()
        }
    }

    #[cold]
    #[inline(never)]
    fn allocate_counted(&self, bytes: usize, system: impl Fn() -> *mut u8) -> *mut u8 {
        if !self.reserve(bytes.cast_signed()) {
            return ptr::null_mut();
        }
        let block = system();
        if block.is_null() {
            self.release(bytes);
        }
        block
    }

    #[inline(never)]
    fn reserve(&self, bytes: isize) -> bool {
        let ceiling = self.ceiling.load(Relaxed).cast_signed();
        let mut live = self.net_bytes.load(Relaxed);
        while let Some(next) = live.checked_add(bytes).filter(|&next| next <= ceiling) {
            match self
                .net_bytes
                .compare_exchange_weak(live, next, Relaxed, Relaxed)
            {
                Ok(_) => {
                    let reserved = next.max(0).cast_unsigned();
                    if reserved > self.peak.load(Relaxed) {
                        self.peak.fetch_max(reserved, Relaxed);
                    }
                    return true;
                }
                Err(now) => live = now,
            }
        }
        false
    }

    #[cold]
    #[inline(never)]
    fn free_counted(&self, bytes: usize, system: impl Fn()) {
        system();
        self.release(bytes);
    }

    fn release(&self, bytes: usize) {
        self.net_bytes.fetch_sub(bytes.cast_signed(), Relaxed);
    }

    /// Serves a request with `System`. It is a separate function, so a block
    /// of the arena does not pay for the registers that `System` needs.
    ///
    /// # Safety
    ///
    /// The contract is that of [`GlobalAlloc::alloc`].
    #[inline(never)]
    #[allow(unsafe_code, reason = "a request that the arena does not serve")]
    unsafe fn allocate_from_system(&self, layout: Layout) -> *mut u8 {
        // SAFETY: The caller keeps the contract of `GlobalAlloc::alloc`.
        self.allocate(layout.size(), move || unsafe { System.alloc(layout) })
    }

    /// Changes the size of a block that the arena holds.
    ///
    /// # Safety
    ///
    /// The contract is that of [`GlobalAlloc::realloc`].
    #[allow(unsafe_code, reason = "a block of the arena moves")]
    unsafe fn reallocate_in_arena(&self, block: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        if self.counting() {
            if let Some(less) = layout.size().checked_sub(size) {
                self.release(less);
                return block;
            }
        } else if arena::resize_in_place(block, layout.size(), size) {
            return block;
        }
        // SAFETY: The caller keeps the contract of `GlobalAlloc::realloc`, so
        // `size` is valid for the alignment of `layout`. The two blocks are
        // different, and each one has the bytes of the smaller size.
        unsafe {
            let moved = self.alloc(Layout::from_size_align_unchecked(size, layout.align()));
            if !moved.is_null() {
                ptr::copy_nonoverlapping(block, moved, layout.size().min(size));
                self.dealloc(block, layout);
            }
            moved
        }
    }

    #[inline(always)]
    fn arena_block(&self, layout: Layout) -> *mut u8 {
        if self.counting() {
            ptr::null_mut()
        } else {
            arena::allocate(layout)
        }
    }
}

impl Default for CountingAllocator {
    fn default() -> Self {
        Self::new()
    }
}

// SAFETY: A block comes from the arena or from `System`, and its address
// tells which one, so each method gives a block back to its owner. A block of
// the arena has the size of its layout or more and an alignment of 16, and
// `System` gets its layout and pointer without a change. The count only
// decides whether a request goes to `System`, and a refused request returns
// null, which the contract permits. A layout size, a `realloc` size and the
// ceiling are at most `isize::MAX`, so `cast_signed` keeps each value.
#[allow(unsafe_code, reason = "GlobalAlloc wrapper over the arena and System")]
unsafe impl GlobalAlloc for CountingAllocator {
    #[inline(never)]
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let block = self.arena_block(layout);
        if !block.is_null() {
            return block;
        }
        // SAFETY: The caller keeps the contract of `GlobalAlloc::alloc`.
        unsafe { self.allocate_from_system(layout) }
    }

    #[inline(never)]
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let block = self.arena_block(layout);
        if !block.is_null() {
            // SAFETY: The block has the size of `layout` or more.
            unsafe { block.write_bytes(0, layout.size()) };
            return block;
        }
        // SAFETY: The caller keeps the contract of `GlobalAlloc::alloc_zeroed`.
        self.allocate(layout.size(), move || unsafe {
            System.alloc_zeroed(layout)
        })
    }

    #[inline(never)]
    unsafe fn dealloc(&self, block: *mut u8, layout: Layout) {
        if arena::holds(block) {
            // SAFETY: The arena holds the block, and the caller releases it with its layout.
            unsafe { arena::release(block, layout.size()) };
            if self.counting() {
                self.release(layout.size());
            }
            return;
        }
        // SAFETY: The caller keeps the contract of `GlobalAlloc::dealloc`.
        let system = move || unsafe { System.dealloc(block, layout) };
        if self.counting() {
            self.free_counted(layout.size(), system);
        } else {
            system();
        }
    }

    #[inline(never)]
    unsafe fn realloc(&self, block: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        if arena::holds(block) {
            // SAFETY: The caller keeps the contract of `GlobalAlloc::realloc`.
            return unsafe { self.reallocate_in_arena(block, layout, size) };
        }
        let Some(growth) = size.checked_sub(layout.size()) else {
            // SAFETY: The caller keeps the contract of `GlobalAlloc::realloc`.
            let moved = unsafe { System.realloc(block, layout, size) };
            if !moved.is_null() && self.counting() {
                self.release(layout.size() - size);
            }
            return moved;
        };
        // SAFETY: The caller keeps the contract of `GlobalAlloc::realloc`.
        self.allocate(growth, move || unsafe {
            System.realloc(block, layout, size)
        })
    }
}

#[cfg(test)]
#[allow(
    unsafe_code,
    clippy::unwrap_used,
    reason = "the tests call the allocator as the standard library does"
)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::AtomicUsize;

    use super::*;

    const KIB: usize = 1 << 10;

    struct Block<'a> {
        allocator: &'a CountingAllocator,
        start: *mut u8,
        layout: Layout,
    }

    fn take(allocator: &CountingAllocator, bytes: usize) -> Option<Block<'_>> {
        let layout = Layout::from_size_align(bytes, 8).unwrap();
        // SAFETY: The layout has a size above 0.
        let start = unsafe { allocator.alloc(layout) };
        (!start.is_null()).then(|| Block {
            allocator,
            start,
            layout,
        })
    }

    impl Block<'_> {
        fn resize(&mut self, bytes: usize) -> bool {
            // SAFETY: `start` came from this allocator with `layout`, and `bytes` is above 0.
            let moved = unsafe { self.allocator.realloc(self.start, self.layout, bytes) };
            if moved.is_null() {
                return false;
            }
            self.start = moved;
            self.layout = Layout::from_size_align(bytes, 8).unwrap();
            true
        }
    }

    impl Drop for Block<'_> {
        fn drop(&mut self) {
            // SAFETY: `start` came from this allocator with `layout`, and only this drop releases it.
            unsafe { self.allocator.dealloc(self.start, self.layout) };
        }
    }

    fn limited(bytes: usize) -> CountingAllocator {
        let allocator = CountingAllocator::new();
        allocator.limit(NonZeroUsize::new(bytes).unwrap());
        allocator
    }

    #[test]
    fn a_request_above_the_ceiling_fails_until_a_release_makes_room() {
        let allocator = limited(400 * KIB);
        let first = take(&allocator, 300 * KIB).unwrap();
        assert!(take(&allocator, 200 * KIB).is_none());
        assert_eq!(allocator.live(), 300 * KIB);
        drop(first);
        let second = take(&allocator, 200 * KIB).unwrap();
        assert_eq!(allocator.live(), 200 * KIB);
        drop(second);
        assert_eq!(allocator.live(), 0);
        assert_eq!(allocator.peak(), 300 * KIB);
        allocator.reset_peak();
        assert_eq!(allocator.peak(), 0);
    }

    #[test]
    fn the_count_starts_at_the_first_limit_and_is_never_below_zero() {
        let allocator = CountingAllocator::new();
        let earlier = take(&allocator, 100 * KIB).unwrap();
        assert_eq!(allocator.live(), 0);
        allocator.limit(NonZeroUsize::MAX);
        drop(earlier);
        assert_eq!(allocator.live(), 0);
        let later = take(&allocator, 300 * KIB).unwrap();
        assert_eq!(allocator.live(), 200 * KIB);
        drop(later);
    }

    #[test]
    fn a_refused_growth_keeps_the_block_and_a_shrink_releases_bytes() {
        let allocator = limited(400 * KIB);
        let mut block = take(&allocator, 100 * KIB).unwrap();
        // SAFETY: The write stays inside the block that `take` gave.
        unsafe { block.start.write_bytes(7, 100 * KIB) };
        assert!(!block.resize(800 * KIB));
        // SAFETY: A refused growth keeps the block, so its last byte stays in it.
        assert_eq!(unsafe { block.start.add(100 * KIB - 1).read() }, 7);
        assert_eq!(allocator.live(), 100 * KIB);
        assert!(block.resize(300 * KIB));
        assert_eq!(allocator.live(), 300 * KIB);
        assert!(block.resize(50 * KIB));
        assert_eq!(allocator.live(), 50 * KIB);
    }

    #[test]
    fn threads_that_race_never_pass_the_ceiling() {
        let allocator = Arc::new(limited(4 * 64 * KIB));
        let most = Arc::new(AtomicUsize::new(0));
        let granted = Arc::new(AtomicUsize::new(0));
        let threads: Vec<_> = (0..16)
            .map(|_| {
                let (allocator, most, granted) = (allocator.clone(), most.clone(), granted.clone());
                std::thread::spawn(move || {
                    for _ in 0..20_000 {
                        if let Some(block) = take(&allocator, 64 * KIB) {
                            most.fetch_max(allocator.live(), Relaxed);
                            granted.fetch_add(1, Relaxed);
                            std::thread::yield_now();
                            drop(block);
                        }
                    }
                })
            })
            .collect();
        for thread in threads {
            thread.join().unwrap();
        }
        assert!(granted.load(Relaxed) > 0);
        assert!(
            most.load(Relaxed) <= 4 * 64 * KIB,
            "{} bytes at one time",
            most.load(Relaxed)
        );
        assert_eq!(allocator.live(), 0);
    }
}
