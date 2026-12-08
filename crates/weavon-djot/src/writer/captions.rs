//! Pandoc writes the caption of a table as inline text: its blocks are
//! joined with hard line breaks, and a caption without text is left out.
//! This pass rewrites each table caption that way before the writer runs.
//!
//! Both walks stop below `limit` levels, where the writer fails anyway.

use weavon_ast::{Block, Inline, Table};
use weavon_core::shared::blocks_to_inlines;

/// Whether a table caption in `blocks` is not yet one block of text.
pub(super) fn any_to_flatten(blocks: &[Block], limit: usize) -> bool {
    blocks.iter().any(|block| block_needs(block, limit))
}

/// Rewrites each table caption in `blocks` as inline text.
pub(super) fn flatten(blocks: &mut [Block], limit: usize) {
    for block in blocks {
        flatten_block(block, limit);
    }
}

fn flat(table: &Table) -> bool {
    match table.caption.long.as_slice() {
        [] => true,
        [Block::Plain(nodes) | Block::Para(nodes)] => !nodes.is_empty(),
        _ => false,
    }
}

fn block_needs(block: &Block, limit: usize) -> bool {
    let Some(limit) = limit.checked_sub(1) else {
        return false;
    };
    let blocks = |blocks: &[Block]| any_to_flatten(blocks, limit);
    let inlines = |nodes: &[Inline]| nodes.iter().any(|node| inline_needs(node, limit));
    match block {
        Block::Plain(nodes) | Block::Para(nodes) => inlines(nodes),
        Block::Header(b) => inlines(&b.2),
        Block::LineBlock(lines) => lines.iter().any(|line| inlines(line)),
        Block::BlockQuote(children) => blocks(children),
        Block::Div(b) => blocks(&b.1),
        Block::BulletList(items) => items.iter().any(|item| blocks(item)),
        Block::OrderedList(b) => b.1.iter().any(|item| blocks(item)),
        Block::DefinitionList(items) => items
            .iter()
            .any(|(term, defs)| inlines(term) || defs.iter().any(|def| blocks(def))),
        Block::Figure(b) => blocks(&b.1.long) || blocks(&b.2),
        Block::Table(table) => {
            !flat(table)
                || blocks(&table.caption.long)
                || table_rows(table).any(|row| row.cells.iter().any(|cell| blocks(&cell.content)))
        }
        Block::CodeBlock(..) | Block::RawBlock(..) | Block::HorizontalRule => false,
    }
}

fn inline_needs(node: &Inline, limit: usize) -> bool {
    let Some(limit) = limit.checked_sub(1) else {
        return false;
    };
    let inlines = |nodes: &[Inline]| nodes.iter().any(|node| inline_needs(node, limit));
    match node {
        Inline::Emph(nodes)
        | Inline::Underline(nodes)
        | Inline::Strong(nodes)
        | Inline::Strikeout(nodes)
        | Inline::Superscript(nodes)
        | Inline::Subscript(nodes)
        | Inline::SmallCaps(nodes)
        | Inline::Quoted(_, nodes) => inlines(nodes),
        Inline::Link(b) | Inline::Image(b) => inlines(&b.1),
        Inline::Span(b) => inlines(&b.1),
        Inline::Cite(b) => inlines(&b.1),
        Inline::Note(blocks) => any_to_flatten(blocks, limit),
        _ => false,
    }
}

fn flatten_block(block: &mut Block, limit: usize) {
    let Some(limit) = limit.checked_sub(1) else {
        return;
    };
    let inlines = |nodes: &mut [Inline]| nodes.iter_mut().for_each(|n| flatten_inline(n, limit));
    match block {
        Block::Plain(nodes) | Block::Para(nodes) => inlines(nodes),
        Block::Header(b) => inlines(&mut b.2),
        Block::LineBlock(lines) => lines.iter_mut().for_each(|line| inlines(line)),
        Block::BlockQuote(children) => flatten(children, limit),
        Block::Div(b) => flatten(&mut b.1, limit),
        Block::BulletList(items) => items.iter_mut().for_each(|item| flatten(item, limit)),
        Block::OrderedList(b) => b.1.iter_mut().for_each(|item| flatten(item, limit)),
        Block::DefinitionList(items) => {
            for (term, defs) in items {
                inlines(term);
                defs.iter_mut().for_each(|def| flatten(def, limit));
            }
        }
        Block::Figure(b) => {
            flatten(&mut b.1.long, limit);
            flatten(&mut b.2, limit);
        }
        Block::Table(table) => {
            for row in table_rows_mut(table) {
                for cell in &mut row.cells {
                    flatten(&mut cell.content, limit);
                }
            }
            flatten(&mut table.caption.long, limit);
            if !flat(table) {
                // Past the limit the caption stays, and the writer fails on it.
                if let Some(nodes) = blocks_to_inlines(&table.caption.long, limit) {
                    table.caption.long = if nodes.is_empty() {
                        Vec::new()
                    } else {
                        vec![Block::Plain(nodes)]
                    };
                }
            }
        }
        Block::CodeBlock(..) | Block::RawBlock(..) | Block::HorizontalRule => {}
    }
}

fn flatten_inline(node: &mut Inline, limit: usize) {
    let Some(limit) = limit.checked_sub(1) else {
        return;
    };
    let inlines = |nodes: &mut [Inline]| nodes.iter_mut().for_each(|n| flatten_inline(n, limit));
    match node {
        Inline::Emph(nodes)
        | Inline::Underline(nodes)
        | Inline::Strong(nodes)
        | Inline::Strikeout(nodes)
        | Inline::Superscript(nodes)
        | Inline::Subscript(nodes)
        | Inline::SmallCaps(nodes)
        | Inline::Quoted(_, nodes) => inlines(nodes),
        Inline::Link(b) | Inline::Image(b) => inlines(&mut b.1),
        Inline::Span(b) => inlines(&mut b.1),
        Inline::Cite(b) => inlines(&mut b.1),
        Inline::Note(blocks) => flatten(blocks, limit),
        _ => {}
    }
}

fn table_rows(table: &Table) -> impl Iterator<Item = &weavon_ast::Row> {
    table
        .head
        .rows
        .iter()
        .chain(
            table
                .bodies
                .iter()
                .flat_map(|body| body.head.iter().chain(&body.body)),
        )
        .chain(&table.foot.rows)
}

fn table_rows_mut(table: &mut Table) -> impl Iterator<Item = &mut weavon_ast::Row> {
    table
        .head
        .rows
        .iter_mut()
        .chain(
            table
                .bodies
                .iter_mut()
                .flat_map(|body| body.head.iter_mut().chain(&mut body.body)),
        )
        .chain(&mut table.foot.rows)
}
