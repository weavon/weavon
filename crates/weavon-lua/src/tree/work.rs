//! The estimate of the work that a writer has with a document whose nodes
//! share subtrees.

use std::collections::HashMap;

use super::{Field, Kind, Node};

/// Gives `visit` each element below `node` that has no other element between.
/// The flag tells whether the element counts for the work of `node`.
fn elements<'a>(node: &'a Node, visit: &mut dyn FnMut(&'a Node, bool)) {
    for field in node.fields() {
        elements_of_field(node.kind(), field, visit);
    }
}

fn elements_of_field<'a>(kind: Kind, field: &'a Field, visit: &mut dyn FnMut(&'a Node, bool)) {
    let in_inline = kind.is_inline() || kind == Kind::Citation;
    let mut each = |items: &'a [Node], counts| items.iter().for_each(|item| visit(item, counts));
    match field {
        Field::Inlines(items) => each(items, in_inline),
        Field::Blocks(items) => each(items, kind != Kind::Pandoc),
        Field::Lines(lines) => lines.iter().for_each(|line| each(line, in_inline)),
        Field::Items(items) => items.iter().for_each(|item| each(item, true)),
        Field::Definitions(items) => {
            for (term, definitions) in items {
                each(term, false);
                definitions.iter().for_each(|item| each(item, true));
            }
        }
        Field::Node(node) => elements(node, visit),
        Field::Nodes(nodes) => nodes.iter().for_each(|node| elements(node, visit)),
        Field::List(values) => (values.iter()).for_each(|v| elements_of_field(kind, v, visit)),
        Field::Map(map) | Field::Meta(map) => {
            (map.values()).for_each(|value| elements_of_field(kind, value, visit));
        }
        _ => {}
    }
}

/// The number of rows below `node`, and the most bytes of a cell.
fn rows(node: &Node) -> (usize, usize) {
    let mut found = (0, 0);
    for field in node.fields() {
        let nodes = match field {
            Field::Node(node) => std::slice::from_ref(node),
            Field::Nodes(nodes) => nodes,
            _ => continue,
        };
        for node in nodes {
            let (count, bytes) = match node.kind() {
                Kind::Row => (1, rows(node).1),
                Kind::Cell => (0, node.stats().bytes),
                _ => rows(node),
            };
            found = (found.0 + count, bytes.max(found.1));
        }
    }
    found
}

/// The work for the nested elements of a document, and the padding of its
/// tables. A subtree that several nodes share is read one time.
pub(crate) fn write_work_estimate(doc: &Node) -> (usize, usize) {
    enum Step<'a> {
        Open(&'a Node, bool),
        Close(&'a Node, bool),
    }
    let mut done: HashMap<usize, (usize, usize)> = HashMap::new();
    let mut steps = vec![Step::Open(doc, false)];
    let mut open: Vec<(usize, usize)> = Vec::new();
    let mut sum = (0_usize, 0_usize);
    while let Some(step) = steps.pop() {
        let (node, counts, below) = match step {
            Step::Open(node, counts) => match done.get(&node.ptr_id()) {
                Some(below) => (node, counts, *below),
                None => {
                    open.push(std::mem::take(&mut sum));
                    steps.push(Step::Close(node, counts));
                    elements(node, &mut |child, counts| {
                        // Most elements are words and spaces, with nothing to remember.
                        if !matches!(child.kind(), Kind::Str | Kind::Space | Kind::SoftBreak) {
                            steps.push(Step::Open(child, counts));
                        } else if counts {
                            sum.0 = sum.0.saturating_add(child.stats().nodes);
                        }
                    });
                    continue;
                }
            },
            Step::Close(node, counts) => {
                let mut below = std::mem::replace(&mut sum, open.pop().unwrap_or_default());
                if node.kind() == Kind::Table {
                    let (rows, cell) = rows(node);
                    below.1 = below.1.saturating_add(rows.saturating_mul(cell));
                }
                done.insert(node.ptr_id(), below);
                (node, counts, below)
            }
        };
        let own = if counts { node.stats().nodes } else { 0 };
        sum.0 = sum.0.saturating_add(below.0).saturating_add(own);
        sum.1 = sum.1.saturating_add(below.1);
    }
    sum
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_shared_cell_or_citation_one_time() {
        let lua = mlua::Lua::new();
        let node = |kind, field| Node::trusted(&lua, kind, [field]).unwrap();
        let mut block = node(Kind::Para, Field::Inlines(Vec::new()));
        let mut inline = node(Kind::Emph, Field::Inlines(Vec::new()));
        for _ in 0..100 {
            let cell = node(Kind::Cell, Field::Blocks(vec![block]));
            let row = node(Kind::Row, Field::Nodes(vec![cell.clone(), cell]));
            block = node(Kind::Table, Field::Nodes(vec![row]));
            let citation = node(Kind::Citation, Field::Inlines(vec![inline]));
            inline = node(Kind::Cite, Field::Nodes(vec![citation.clone(), citation]));
        }
        let blocks = vec![block, node(Kind::Para, Field::Inlines(vec![inline]))];
        let doc = node(Kind::Pandoc, Field::Blocks(blocks));
        assert_eq!(write_work_estimate(&doc).0, usize::MAX);
    }
}
