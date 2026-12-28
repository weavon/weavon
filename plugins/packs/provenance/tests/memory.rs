//! The memory of a program that runs the plugin on damaged files many times.

mod fixtures;

use std::num::NonZeroUsize;

use weavon_alloc::CountingAllocator;
use weavon_plugin_kit::testing::{check_memory, module};

use fixtures::damage;

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator::new();

#[test]
fn failed_runs_leave_no_memory_in_use() {
    ALLOCATOR.limit(NonZeroUsize::MAX);
    let module = module("weavon-plugin-provenance");
    check_memory(module, ::provenance::run, &damage::cases(), || {
        ALLOCATOR.live()
    });
}
