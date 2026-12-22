//! Pandoc writes the caption of a table as inline text: its blocks are
//! joined with hard line breaks, and a caption without text is left out.
//! This pass rewrites each table caption that way before the writer runs.

use weavon_ast::walk::{query_blocks, walk_blocks_mut};
use weavon_ast::{Block, Pandoc};
use weavon_core::shared::blocks_to_inlines;

/// Returns a copy of `doc` with each table caption as inline text, or `None`
/// when each caption already is.
pub(super) fn flatten(doc: &Pandoc, limit: usize) -> Option<Pandoc> {
    let mut found = false;
    query_blocks(&doc.blocks, |block| found |= !flat(block));
    found.then(|| {
        let mut doc = doc.clone();
        walk_blocks_mut(&mut doc.blocks, |block| {
            // Past the limit the caption stays, and the writer fails on it.
            if !flat(block)
                && let Block::Table(table) = block
                && let Some(nodes) = blocks_to_inlines(&table.caption.long, limit)
            {
                table.caption.long.clear();
                if !nodes.is_empty() {
                    table.caption.long.push(Block::Plain(nodes));
                }
            }
        });
        doc
    })
}

fn flat(block: &Block) -> bool {
    let Block::Table(table) = block else {
        return true;
    };
    match table.caption.long.as_slice() {
        [] => true,
        [Block::Plain(nodes) | Block::Para(nodes)] => !nodes.is_empty(),
        _ => false,
    }
}
