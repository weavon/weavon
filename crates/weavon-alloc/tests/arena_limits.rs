//! The allocator before the arena is open and after the arena is full.

#![allow(
    unsafe_code,
    clippy::unwrap_used,
    reason = "the test calls the allocator as the standard library does"
)]

use std::alloc::{GlobalAlloc, Layout};

use weavon_alloc::{CountingAllocator, arena};

const LARGEST: usize = 2 << 10;
const REGION: usize = 16 << 20;

fn take(allocator: &CountingAllocator, bytes: usize) -> usize {
    let layout = Layout::from_size_align(bytes, 8).unwrap();
    // SAFETY: The layout has a size above 0.
    let start = unsafe { allocator.alloc(layout) };
    assert!(!start.is_null());
    start.expose_provenance()
}

#[test]
fn the_system_serves_a_closed_and_a_full_arena() {
    let allocator = CountingAllocator::new();
    let closed: Vec<_> = (0..64).map(|_| take(&allocator, LARGEST)).collect();

    arena::open();
    arena::open();
    let open: Vec<_> = (0..REGION / LARGEST)
        .map(|_| take(&allocator, LARGEST))
        .collect();
    let (first, last) = (*open.iter().min().unwrap(), *open.iter().max().unwrap());
    assert_eq!(last - first, REGION - LARGEST, "one region without a gap");
    assert!(closed.iter().all(|block| !(first..=last).contains(block)));

    for bytes in [1, 16, LARGEST, LARGEST + 1] {
        assert!(!(first..=last).contains(&take(&allocator, bytes)));
    }

    let layout = Layout::from_size_align(LARGEST, 8).unwrap();
    let start = std::ptr::with_exposed_provenance_mut(open[7]);
    // SAFETY: `take` gave the block with this layout, and nothing uses it.
    unsafe { allocator.dealloc(start, layout) };
    assert_eq!(take(&allocator, LARGEST), open[7]);
    assert!(!(first..=last).contains(&take(&allocator, LARGEST)));
}
