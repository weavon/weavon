//! Checks that the txt2tags writer refuses a deeply nested list within the
//! output budget, before the indentation of its marker lines fills the heap.

use std::num::NonZeroUsize;

use weavon_alloc::CountingAllocator;
use weavon_ast::{Block, Inline, Meta, Pandoc};
use weavon_core::{Context, WriterOptions};

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator::new();

const DEPTH: usize = 16_384;
const HEAP_CEILING: usize = 64 << 20;

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

fn deep_list() -> Pandoc {
    let mut block = Block::Plain(vec![Inline::Str("a".into())]);
    for _ in 0..DEPTH {
        block = Block::BulletList(vec![vec![block]]);
    }
    Pandoc {
        meta: Meta::default(),
        blocks: vec![block],
    }
}

fn write_deep_list() -> TestResult<String> {
    let doc = deep_list();
    let writer = weavon_light::writer("t2t").ok_or("Missing writer.")?;
    let mut context = Context::pure();
    context.limits.max_nesting_depth = DEPTH + 1;
    ALLOCATOR.limit(NonZeroUsize::new(HEAP_CEILING).ok_or("Zero ceiling.")?);
    let result = writer.write(&doc, &WriterOptions::default(), &mut context);
    Ok(match result {
        Ok(_) => String::new(),
        Err(error) => error.to_string(),
    })
}

#[test]
fn t2t_writer_refuses_a_deep_list_within_the_heap_ceiling() -> TestResult {
    let message = std::thread::Builder::new()
        .stack_size(1 << 30)
        .spawn(write_deep_list)?
        .join()
        .map_err(|_| "The writer thread panicked.")??;
    assert!(message.contains("output is too large"), "{message}");
    Ok(())
}
