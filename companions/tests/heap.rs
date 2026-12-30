#[global_allocator]
static HEAP: weavon_alloc::CountingAllocator = weavon_alloc::CountingAllocator::new();

pub fn measure<T>(run: impl FnOnce() -> T) -> (T, usize) {
    HEAP.limit(std::num::NonZeroUsize::MAX);
    HEAP.reset_peak();
    let before = HEAP.live();
    let value = run();
    (value, HEAP.peak().saturating_sub(before))
}
