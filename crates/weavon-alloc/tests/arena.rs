//! The arena under the global allocator of a program.

#![allow(
    unsafe_code,
    clippy::unwrap_used,
    reason = "the tests call the allocator as the standard library does, and a failed step stops them"
)]

use std::alloc::{GlobalAlloc, Layout};
use std::collections::BTreeSet;
use std::num::NonZeroUsize;
use std::ptr::NonNull;
use std::sync::{Once, mpsc};

use weavon_alloc::{CountingAllocator, arena};

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator::new();

// The first call of `arena::open` can still reserve the region when a second
// call returns, so the tests wait for the first.
static OPENED: Once = Once::new();

const KIB: usize = 1 << 10;

struct Block<'a> {
    allocator: &'a CountingAllocator,
    start: NonNull<u8>,
    layout: Layout,
    fill: u8,
}

// SAFETY: A block belongs to one owner, and the allocator accepts a release
// on each thread.
unsafe impl Send for Block<'_> {}

impl<'a> Block<'a> {
    fn new(allocator: &'a CountingAllocator, size: usize, align: usize, fill: u8) -> Self {
        let layout = Layout::from_size_align(size, align).unwrap();
        // SAFETY: The layout has a size above 0.
        let start = NonNull::new(unsafe { allocator.alloc(layout) }).unwrap();
        assert_eq!(start.addr().get() % align, 0);
        // SAFETY: The block has `size` bytes.
        unsafe { start.write_bytes(fill, size) };
        Self {
            allocator,
            start,
            layout,
            fill,
        }
    }

    fn assert_content(&self, bytes: usize) {
        // SAFETY: The caller gives at most the size of the block, and `new`
        // or `resize` wrote each byte.
        let content = unsafe { std::slice::from_raw_parts(self.start.as_ptr(), bytes) };
        assert!(content.iter().all(|&byte| byte == self.fill));
    }

    fn resize(&mut self, size: usize) {
        self.assert_content(self.layout.size());
        // SAFETY: `start` came from this allocator with `layout`, and `size` is above 0.
        let start = unsafe { (self.allocator).realloc(self.start.as_ptr(), self.layout, size) };
        let start = NonNull::new(start).unwrap();
        let kept = self.layout.size().min(size);
        self.start = start;
        self.layout = Layout::from_size_align(size, self.layout.align()).unwrap();
        assert_eq!(start.addr().get() % self.layout.align(), 0);
        self.assert_content(kept);
        // SAFETY: The block has `size` bytes.
        unsafe { start.write_bytes(self.fill, size) };
    }
}

impl Drop for Block<'_> {
    fn drop(&mut self) {
        self.assert_content(self.layout.size());
        // SAFETY: `start` came from this allocator with `layout`, and only
        // this drop releases it.
        unsafe { self.allocator.dealloc(self.start.as_ptr(), self.layout) };
    }
}

fn random(state: &mut u64) -> usize {
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    (*state >> 16) as usize
}

fn sizes() -> impl Iterator<Item = usize> {
    (1..=66)
        .chain((5..=130).map(|step| step * 16))
        .chain([3 * KIB, 32 * KIB, 200 * KIB])
        .flat_map(|size| [size - 1, size, size + 1])
        .filter(|&size| size > 0)
}

#[test]
fn each_size_and_alignment_gets_its_own_bytes() {
    OPENED.call_once(arena::open);
    for align in (0..=12).map(|shift| 1 << shift) {
        let blocks: Vec<_> = sizes()
            .enumerate()
            .map(|(index, size)| Block::new(&ALLOCATOR, size, align, index as u8))
            .collect();
        let mut starts = BTreeSet::new();
        for block in &blocks {
            assert!(starts.insert(block.start.addr().get()));
        }
    }
}

#[test]
fn zeroed_memory_is_zero_after_another_use() {
    OPENED.call_once(arena::open);
    for size in sizes() {
        drop(Block::new(&ALLOCATOR, size, 8, 0xff));
        let layout = Layout::from_size_align(size, 8).unwrap();
        // SAFETY: The layout has a size above 0, and the block goes back with it.
        unsafe {
            let start = ALLOCATOR.alloc_zeroed(layout);
            assert!(
                std::slice::from_raw_parts(start, size)
                    .iter()
                    .all(|&byte| byte == 0)
            );
            ALLOCATOR.dealloc(start, layout);
        }
    }
}

#[test]
fn a_block_keeps_its_content_when_its_size_changes() {
    OPENED.call_once(arena::open);
    for align in [8, 64] {
        for (index, size) in sizes().enumerate() {
            let mut block = Block::new(&ALLOCATOR, size, align, index as u8);
            let neighbour = Block::new(&ALLOCATOR, size, align, !(index as u8));
            for next in [size + 1, 2 * size, 3 * KIB, 1, size + 3] {
                block.resize(next);
            }
            drop(neighbour);
            block.resize(size);
        }
    }
}

#[test]
fn a_smaller_request_releases_the_rest_of_its_block() {
    OPENED.call_once(arena::open);
    let mut large = [1, 2].map(|fill| Block::new(&ALLOCATOR, 2 * KIB, 8, fill));
    let mut starts = large.each_ref().map(|block| block.start.addr().get());
    for block in large.iter_mut().rev() {
        block.resize(16);
    }
    let mut next = [3, 4].map(|fill| Block::new(&ALLOCATOR, 2 * KIB, 8, fill));
    next.sort_by_key(|block| block.start);
    starts.sort_unstable();
    for (block, start) in next.iter().zip(starts) {
        assert!(block.start.addr().get() - start <= 32);
    }
}

#[test]
fn threads_give_blocks_to_each_other_and_none_has_two_owners() {
    OPENED.call_once(arena::open);
    let (senders, receivers): (Vec<_>, Vec<_>) = (0..8).map(|_| mpsc::channel()).unzip();
    std::thread::scope(|scope| {
        for (index, receiver) in receivers.into_iter().enumerate() {
            let next = senders[(index + 1) % 8].clone();
            scope.spawn(move || {
                let mut state = 0x9e37_79b9 + index as u64;
                let mut kept = Vec::new();
                for step in 0..5_000 {
                    let widest = (4 * KIB) >> (random(&mut state) % 8);
                    let size = 1 + random(&mut state) % widest;
                    let fill = random(&mut state) as u8;
                    kept.push(Block::new(&ALLOCATOR, size, 8, fill));
                    let chosen = random(&mut state) % kept.len();
                    match random(&mut state) % 4 {
                        0 => drop(kept.swap_remove(chosen)),
                        1 => kept[chosen].resize(size),
                        2 => drop(next.send(kept.swap_remove(chosen))),
                        _ => {}
                    }
                    while let Ok(block) = receiver.try_recv() {
                        drop(block);
                    }
                    if step % 1_000 == 0 {
                        kept.clear();
                    }
                }
            });
        }
        drop(senders);
    });
}

#[test]
fn a_limit_counts_the_blocks_that_were_in_the_arena() {
    OPENED.call_once(arena::open);
    let allocator = CountingAllocator::new();
    let early = Block::new(&allocator, KIB, 8, 1);
    let mut moved = Block::new(&allocator, KIB, 8, 2);
    allocator.limit(NonZeroUsize::new(16 * KIB).unwrap());
    assert_eq!(allocator.live(), 0);

    let counted = Block::new(&allocator, 8 * KIB, 8, 3);
    assert_eq!(allocator.live(), 8 * KIB);
    let layout = Layout::from_size_align(12 * KIB, 8).unwrap();
    // SAFETY: The layout has a size above 0.
    assert!(unsafe { allocator.alloc(layout) }.is_null());

    moved.resize(3 * KIB);
    assert_eq!(allocator.live(), 10 * KIB);
    moved.resize(2 * KIB);
    assert_eq!(allocator.live(), 9 * KIB);
    drop(early);
    assert_eq!(allocator.live(), 8 * KIB);
    drop(counted);
    drop(moved);
    assert_eq!(allocator.live(), 0);
}

#[test]
fn a_limited_shrink_keeps_the_block() {
    OPENED.call_once(arena::open);
    let allocator = CountingAllocator::new();
    let mut early = Block::new(&allocator, KIB, 8, 5);
    allocator.limit(NonZeroUsize::new(1).unwrap());
    early.resize(100);
    assert_eq!(allocator.live(), 0);
}
