use crate::shared::IntoText;
use weavon_ast::{Attr, Block, Inline, MetaValue, Part, Table};

use crate::{Error, Result};

enum Node<'a> {
    Block(&'a Block),
    Inline(&'a Inline),
    Meta(&'a MetaValue),
}

/// Checks tree depth before recursive operations. Calls `visit_table` for each table.
pub fn inspect_tree<'a>(
    blocks: &'a [Block],
    mut meta: impl Iterator<Item = &'a MetaValue>,
    max_depth: usize,
    mut visit_table: impl FnMut(&Table),
) -> Result<()> {
    inspect_tree_dyn(blocks, &mut meta, max_depth, &mut visit_table)
}

#[inline(never)]
fn inspect_tree_dyn<'a>(
    blocks: &'a [Block],
    meta: &mut dyn Iterator<Item = &'a MetaValue>,
    max_depth: usize,
    visit_table: &mut dyn FnMut(&Table),
) -> Result<()> {
    use Node::{Block as B, Inline as I, Meta as M};
    let mut pending = Vec::new();
    pending.extend(blocks.iter().map(|b| (1, B(b))));
    pending.extend(meta.map(|m| (1, M(m))));
    while let Some((depth, node)) = pending.pop() {
        if depth > max_depth {
            return Err(Error::Parse(
                cold!("the document is nested too deeply").into_text(),
            ));
        }
        let child = depth + 1;
        let mut push = |part: Part<'a>| match part {
            Part::Inlines(items) | Part::ShortCaption(items) => {
                pending.extend(items.iter().map(|inline| (child, I(inline))));
            }
            Part::Blocks(items) | Part::Caption(items) => {
                pending.extend(items.iter().map(|block| (child, B(block))));
            }
        };
        match node {
            B(block) => {
                if let Block::Table(table) = block {
                    visit_table(table);
                }
                block.each_part(&mut push);
            }
            I(inline) => inline.each_part(&mut push),
            M(MetaValue::MetaInlines(items)) => push(Part::Inlines(items)),
            M(MetaValue::MetaBlocks(items)) => push(Part::Blocks(items)),
            M(MetaValue::MetaList(items)) => pending.extend(items.iter().map(|m| (child, M(m)))),
            M(MetaValue::MetaMap(items)) => pending.extend(items.values().map(|m| (child, M(m)))),
            M(MetaValue::MetaBool(_) | MetaValue::MetaString(_)) => {}
        }
    }
    Ok(())
}

/// Visits the attributes of a block and of its table parts, if it is a table.
pub fn block_attrs(block: &mut Block, mut visit: impl FnMut(&mut Attr)) {
    block.each_attr_mut(&mut visit);
}

/// Returns the attributes of an inline element, if it has attributes.
pub fn inline_attr(inline: &mut Inline) -> Option<&mut Attr> {
    inline.attr_mut()
}
