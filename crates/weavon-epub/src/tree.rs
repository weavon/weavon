use crate::CrateResult as Result;
use weavon_ast::{Block, Meta};
use weavon_core::shared::chunks::inspect_tree;

pub(crate) use weavon_core::shared::chunks::{block_attrs, inline_attr};

/// Bounds recursive calls to shared tree and HTML functions on a 2 MiB stack.
pub(crate) const STACK_DEPTH: usize = 128;

#[inline(never)]
pub(crate) fn inspect(blocks: &[Block], meta: Option<&Meta>, max_depth: usize) -> Result<usize> {
    let mut cells = 0usize;
    let meta_iter = meta.into_iter().flat_map(|m| m.0.values());
    inspect_tree(blocks, meta_iter, max_depth.min(STACK_DEPTH), |table| {
        let width = table.col_specs.len();
        cells = cells.saturating_add(width);
        for row in table.rows() {
            // The HTML reader pads short rows with empty cells.
            let written = row
                .cells
                .iter()
                .filter(|cell| **cell != Default::default())
                .count();
            cells = cells.saturating_add(width.saturating_sub(written));
        }
    })?;
    Ok(cells)
}
