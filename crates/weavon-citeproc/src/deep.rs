//! The depth check of pandoc trees, with a heap stack. The derived `Drop` and
//! `Clone` of the AST recurse, so the crate checks the depth before it clones,
//! and drops deep trees with [`weavon_ast::drop_deep`].

use crate::gather::{Gather as _, Put as _};
use weavon_ast::{Block, Inline, MetaValue, Pandoc, Row};

use crate::markup::TooDeep;

enum Node<'a> {
    Inline(&'a Inline),
    Block(&'a Block),
    Meta(&'a MetaValue),
}

/// Checks that no part of a document (the metadata and the blocks) is
/// nested deeper than `max_depth`. The walks of the citation filter recurse
/// once for each level, so this check comes first.
pub(crate) fn check_document(doc: &Pandoc, max_depth: usize) -> Result<(), TooDeep> {
    let mut pending = Vec::with_capacity(doc.meta.0.len() + doc.blocks.len());
    for value in doc.meta.0.values() {
        pending.push((Node::Meta(value), 1));
    }
    for block in &doc.blocks {
        pending.push((Node::Block(block), 1));
    }
    check(pending, max_depth)
}

/// Checks that no inline and no block (also in a note) is nested deeper
/// than `max_depth`.
pub(crate) fn check_inlines(inlines: &[Inline], max_depth: usize) -> Result<(), TooDeep> {
    let is_text = |inline: &Inline| matches!(inline, Inline::Str(_) | Inline::Space);
    if max_depth > 0 && inlines.iter().all(is_text) {
        return Ok(());
    }
    check(
        inlines.iter().map(|i| (Node::Inline(i), 1)).gather(),
        max_depth,
    )
}

fn check(mut pending: Vec<(Node<'_>, usize)>, max_depth: usize) -> Result<(), TooDeep> {
    let mut children = Vec::new();
    while let Some((node, depth)) = pending.pop() {
        if depth > max_depth {
            return Err(TooDeep);
        }
        push_children(node, &mut children);
        pending.put_all(children.drain(..).map(|child| (child, depth + 1)));
    }
    Ok(())
}

fn push_children<'a>(node: Node<'a>, out: &mut Vec<Node<'a>>) {
    let inlines = |parts: &'a [Inline], out: &mut Vec<Node<'a>>| {
        out.extend(parts.iter().map(Node::Inline));
    };
    let blocks = |parts: &'a [Block], out: &mut Vec<Node<'a>>| {
        out.extend(parts.iter().map(Node::Block));
    };
    let rows = |rows: &'a [Row], out: &mut Vec<Node<'a>>| {
        for row in rows {
            for cell in &row.cells {
                out.extend(cell.content.iter().map(Node::Block));
            }
        }
    };
    match node {
        Node::Meta(value) => match value {
            MetaValue::MetaMap(map) => out.put_all(map.values().map(Node::Meta)),
            MetaValue::MetaList(list) => out.put_all(list.iter().map(Node::Meta)),
            MetaValue::MetaInlines(parts) => inlines(parts, out),
            MetaValue::MetaBlocks(parts) => blocks(parts, out),
            MetaValue::MetaBool(_) | MetaValue::MetaString(_) => {}
        },
        Node::Inline(inline) => match inline {
            Inline::Emph(parts)
            | Inline::Underline(parts)
            | Inline::Strong(parts)
            | Inline::Strikeout(parts)
            | Inline::Superscript(parts)
            | Inline::Subscript(parts)
            | Inline::SmallCaps(parts)
            | Inline::Quoted(_, parts) => inlines(parts, out),
            Inline::Link(b) | Inline::Image(b) => inlines(&b.1, out),
            Inline::Span(b) => inlines(&b.1, out),
            Inline::Cite(b) => {
                inlines(&b.1, out);
                for citation in &b.0 {
                    inlines(&citation.prefix, out);
                    inlines(&citation.suffix, out);
                }
            }
            Inline::Note(parts) => blocks(parts, out),
            Inline::Str(_)
            | Inline::Code(..)
            | Inline::Space
            | Inline::SoftBreak
            | Inline::LineBreak
            | Inline::Math(..)
            | Inline::RawInline(..) => {}
        },
        Node::Block(block) => match block {
            Block::Plain(parts) | Block::Para(parts) => {
                inlines(parts, out);
            }
            Block::Header(b) => {
                inlines(&b.2, out);
            }
            Block::LineBlock(lines) => lines.iter().for_each(|line| inlines(line, out)),
            Block::BlockQuote(parts) => blocks(parts, out),
            Block::Div(b) => blocks(&b.1, out),
            Block::BulletList(items) => {
                items.iter().for_each(|item| blocks(item, out));
            }
            Block::OrderedList(b) => {
                b.1.iter().for_each(|item| blocks(item, out));
            }
            Block::DefinitionList(items) => {
                for (term, definitions) in items {
                    inlines(term, out);
                    definitions.iter().for_each(|d| blocks(d, out));
                }
            }
            Block::Figure(b) => {
                let (_, caption, parts) = &**b;
                if let Some(short) = &caption.short {
                    inlines(short, out);
                }
                blocks(&caption.long, out);
                blocks(parts, out);
            }
            Block::Table(table) => {
                if let Some(short) = &table.caption.short {
                    inlines(short, out);
                }
                blocks(&table.caption.long, out);
                rows(&table.head.rows, out);
                for body in &table.bodies {
                    rows(&body.head, out);
                    rows(&body.body, out);
                }
                rows(&table.foot.rows, out);
            }
            Block::CodeBlock(..) | Block::RawBlock(..) | Block::HorizontalRule => {}
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use weavon_ast::drop_deep;

    fn nested(levels: usize, wrap: fn(Vec<Inline>) -> Inline) -> Vec<Inline> {
        let mut inlines = vec![Inline::Str("x".into())];
        for _ in 0..levels {
            inlines = vec![wrap(inlines)];
        }
        inlines
    }

    #[test]
    fn the_check_counts_inlines_and_note_blocks() {
        let emph = nested(3, Inline::Emph);
        assert_eq!(check_inlines(&emph, 4), Ok(()));
        assert_eq!(check_inlines(&emph, 3), Err(TooDeep));
        drop_deep(emph);
        // A note and its paragraph are two levels.
        let note = nested(2, |parts| Inline::Note(vec![Block::Para(parts)]));
        assert_eq!(check_inlines(&note, 5), Ok(()));
        assert_eq!(check_inlines(&note, 4), Err(TooDeep));
        drop_deep(note);
    }
}
