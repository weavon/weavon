//! The memory of the program after many runs of filters that fail.

#![allow(
    clippy::unwrap_used,
    reason = "a failed step stops the test with a panic"
)]

use std::num::NonZeroUsize;

use weavon_alloc::CountingAllocator;
use weavon_ast::Pandoc;
use weavon_core::{Context, PureHost};
use weavon_wasm_filter::{WasmFilterLimits, run_wasm_filter};

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator::new();

/// Three filters that fail in their `weavon_filter_run`, and a part of the message.
const FILTERS: [(&[u8], &str); 3] = [
    // `memory.grow` by 64 pages, and then `unreachable`.
    (b"\x41\xC0\0\x40\0\x1A\0\x0B", "unreachable"),
    // `i64.load` at the last address.
    (b"\x41\x7F\x29\x03\0\x0B", "out of bounds"),
    // A call of `weavon_filter_run` by itself.
    (b"\x20\0\x20\x01\x10\x01\x0B", "call"),
];

/// A module that has the ABI of a filter, with `body` as the code of its
/// `weavon_filter_run`.
fn module(body: &[u8]) -> Vec<u8> {
    const START: &[u8] = b"\0asm\x01\0\0\0\
        \x01\x0C\x02\x60\x01\x7F\x01\x7F\x60\x02\x7F\x7F\x01\x7E\
        \x03\x03\x02\0\x01\
        \x05\x03\x01\0\x01\
        \x07\x34\x03\x06memory\x02\0\x13weavon_filter_alloc\0\0\x11weavon_filter_run\0\x01";
    /// The code of `weavon_filter_alloc`, which gives the address 1024.
    const ALLOC: &[u8] = b"\x05\0\x41\x80\x08\x0B";
    let run_len = body.len() + 1;
    let code_len = 1 + ALLOC.len() + 1 + run_len;
    let code = [&[10, code_len as u8, 2], ALLOC, &[run_len as u8, 0], body];
    [START, &code.concat()].concat()
}

/// The error of the filter `module`.
fn error(module: &[u8]) -> String {
    let mut context = Context::new(Box::new(PureHost::default()));
    let limits = WasmFilterLimits::default();
    let result = run_wasm_filter(module, &Pandoc::default(), &[], &[], &limits, &mut context);
    result.unwrap_err().to_string()
}

#[test]
fn failed_filters_leave_no_memory_in_use() {
    ALLOCATOR.limit(NonZeroUsize::MAX);
    let filters = FILTERS.map(|(body, message)| (module(body), message));
    let run_times = |count| {
        for (module, message) in filters.iter().cycle().take(count) {
            let error = error(module);
            assert!(error.contains(message), "{error}");
        }
    };
    run_times(filters.len());
    let before = ALLOCATOR.live();
    run_times(1_000);
    assert_eq!(ALLOCATOR.live(), before);
}
