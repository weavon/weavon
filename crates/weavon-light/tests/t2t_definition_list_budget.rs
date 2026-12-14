//! Checks that the txt2tags writer refuses a wide definition list in a deep
//! list within the output budget, before the indentation of its terms and
//! definitions fills the heap.

use std::num::NonZeroUsize;

use weavon_alloc::CountingAllocator;
use weavon_ast::{Block, Inline, Meta, Pandoc};
use weavon_core::{Context, WriterOptions};

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator::new();

const HEAP_CEILING: usize = 64 << 20;

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error + Send + Sync>>;
type Build = fn() -> Block;

fn plain() -> Vec<Block> {
    vec![Block::Plain(vec![Inline::Str("d".into())])]
}

fn term() -> Vec<Inline> {
    vec![Inline::Str("t".into())]
}

fn in_bullets(mut block: Block, depth: usize) -> Block {
    for _ in 0..depth {
        block = Block::BulletList(vec![vec![block]]);
    }
    block
}

fn many_terms(width: usize) -> Block {
    Block::DefinitionList((0..width).map(|_| (term(), vec![plain()])).collect())
}

fn many_definitions(width: usize) -> Block {
    Block::DefinitionList(vec![(term(), (0..width).map(|_| plain()).collect())])
}

fn alternating(levels: usize, width: usize) -> Block {
    let mut block = many_terms(width);
    for _ in 0..levels {
        let mut items: Vec<_> = (1..width).map(|_| (term(), vec![plain()])).collect();
        items.push((term(), vec![vec![Block::BulletList(vec![vec![block]])]]));
        block = Block::DefinitionList(items);
    }
    Block::BulletList(vec![vec![block]])
}

fn write(block: Block) -> TestResult<String> {
    let doc = Pandoc {
        meta: Meta::default(),
        blocks: vec![block],
    };
    let writer = weavon_light::writer("t2t").ok_or("Missing writer.")?;
    let mut context = Context::pure();
    context.limits.max_nesting_depth = usize::MAX;
    ALLOCATOR.limit(NonZeroUsize::new(HEAP_CEILING).ok_or("Zero ceiling.")?);
    let result = writer.write(&doc, &WriterOptions::default(), &mut context);
    Ok(match result {
        Ok(_) => String::new(),
        Err(error) => error.to_string(),
    })
}

fn write_on_big_stack(build: Build) -> TestResult<String> {
    std::thread::Builder::new()
        .stack_size(1 << 30)
        .spawn(move || write(build()))?
        .join()
        .map_err(|_| "The writer thread panicked.")?
}

#[test]
fn t2t_writer_refuses_a_wide_definition_list_in_a_deep_list_within_the_heap_ceiling() -> TestResult
{
    let cases: [(&str, Build); 3] = [
        ("many terms", || in_bullets(many_terms(50_000), 2000)),
        ("many definitions", || {
            in_bullets(many_definitions(50_000), 2000)
        }),
        ("alternating lists", || alternating(1500, 20)),
    ];
    for (name, build) in cases {
        let message = write_on_big_stack(build)?;
        assert!(message.contains("output is too large"), "{name}: {message}");
    }
    Ok(())
}
