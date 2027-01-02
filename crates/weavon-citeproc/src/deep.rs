//! The depth check of pandoc trees, with a heap stack. The derived `Drop` and
//! `Clone` of the AST recurse, so the crate checks the depth before it clones,
//! and drops deep trees with [`weavon_ast::drop_deep`].

use crate::gather::{Gather as _, Put as _};
use weavon_ast::{Block, Inline, MetaValue, Pandoc, Part};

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
    let mut push = |part: Part<'a>| match part {
        Part::Inlines(parts) | Part::ShortCaption(parts) => {
            out.extend(parts.iter().map(Node::Inline));
        }
        Part::Blocks(parts) | Part::Caption(parts) => out.extend(parts.iter().map(Node::Block)),
    };
    match node {
        Node::Inline(inline) => inline.each_part(&mut push),
        Node::Block(block) => block.each_part(&mut push),
        Node::Meta(value) => match value {
            MetaValue::MetaMap(map) => out.put_all(map.values().map(Node::Meta)),
            MetaValue::MetaList(list) => out.put_all(list.iter().map(Node::Meta)),
            MetaValue::MetaInlines(parts) => push(Part::Inlines(parts)),
            MetaValue::MetaBlocks(parts) => push(Part::Blocks(parts)),
            MetaValue::MetaBool(_) | MetaValue::MetaString(_) => {}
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
