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
    let mut done: HashMap<usize, (usize, usize)> = HashMap::new();
    let mut stack = vec![(doc, false)];
    while let Some((node, children_done)) = stack.pop() {
        if done.contains_key(&node.ptr_id()) {
            continue;
        }
        if !children_done {
            stack.push((node, true));
            elements(node, &mut |child, _| stack.push((child, false)));
            continue;
        }
        let (mut work, mut padding) = (0_usize, 0_usize);
        elements(node, &mut |child, counts| {
            let below = done.get(&child.ptr_id()).copied().unwrap_or_default();
            let own = if counts { child.stats().nodes } else { 0 };
            work = work.saturating_add(below.0).saturating_add(own);
            padding = padding.saturating_add(below.1);
        });
        if node.kind() == Kind::Table {
            let (rows, cell) = rows(node);
            padding = padding.saturating_add(rows.saturating_mul(cell));
        }
        done.insert(node.ptr_id(), (work, padding));
    }
    done.get(&doc.ptr_id()).copied().unwrap_or_default()
}
