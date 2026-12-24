//! The numbers and the places of the conflict markers of a document.

use weavon_ast::walk::{Visitor, query};
use weavon_ast::{Attr, Block, Inline, MetaValue, Pandoc, Table};
use weavon_scene::tree::{self, NodeRef, TreeNode, table_rows};

use super::Conflict;
use crate::address::{Step, meta_names, node_address};

/// The class of each conflict marker.
pub(super) const CLASS: &str = "conflict";
/// The attribute with the number of a conflict.
pub(super) const NUMBER: &str = "conflict";
/// The keys of the sides in a map that is a marker.
pub(super) const SIDE_KEYS: [&str; 3] = ["conflict-ours", "conflict-base", "conflict-theirs"];

fn number(attr: &Attr) -> Option<u32> {
    let marked = attr.has_class(CLASS);
    marked.then(|| attr.get(NUMBER)?.parse().ok()).flatten()
}

struct Numbers(Vec<u32>);

impl Visitor for Numbers {
    fn inline(&mut self, inline: &Inline) {
        if let Inline::Span(b) = inline {
            self.0.extend(number(&b.0));
        }
    }
}

fn row_numbers(table: &Table) -> impl Iterator<Item = (u32, u32)> {
    let rows = table_rows(table).enumerate();
    rows.filter_map(|(row, item)| Some((row as u32, number(&item.attr)?)))
}

/// The markers at one node, with the steps after the address of the node.
fn markers(node: &TreeNode<'_>) -> Vec<(u32, Option<Step>)> {
    let mut found = Numbers(Vec::new());
    match node.node {
        NodeRef::Block(Block::Div(b)) => found.0.extend(number(&b.0)),
        NodeRef::Block(Block::Table(table)) => {
            let rows = row_numbers(table);
            return rows.map(|(row, n)| (n, Some(Step::Row(row)))).collect();
        }
        NodeRef::Block(Block::LineBlock(lines)) => {
            for inline in lines.iter().flatten() {
                query(inline, &mut found);
            }
        }
        NodeRef::Meta(MetaValue::MetaMap(map))
            if SIDE_KEYS.iter().any(|key| map.contains_key(*key)) =>
        {
            if let Some(MetaValue::MetaString(text)) = map.get(NUMBER) {
                found.0.extend(text.parse::<u32>().ok());
            }
        }
        _ => {
            for inline in node.inlines().unwrap_or(&[]) {
                query(inline, &mut found);
            }
        }
    }
    found.0.into_iter().map(|number| (number, None)).collect()
}

/// The largest number of a marker, or 0.
pub(super) fn last_number(nodes: &[TreeNode<'_>]) -> u32 {
    let numbers = nodes.iter().flat_map(markers).map(|(number, _)| number);
    numbers.max().unwrap_or(0)
}

/// Sets the address of the marker of each conflict. The numbers of the
/// conflicts follow each other, and a number at the cap can occur again.
pub(super) fn set_addresses(conflicts: &mut [Conflict], doc: &Pandoc) {
    let Some(first) = conflicts.first().map(|conflict| conflict.number) else {
        return;
    };
    let nodes = tree::nodes(doc);
    let names = meta_names(doc, &nodes);
    for (index, node) in nodes.iter().enumerate() {
        for (number, step) in markers(node) {
            let at = number.checked_sub(first).map(|at| at as usize..);
            let marked = at
                .and_then(|at| conflicts.get_mut(at))
                .into_iter()
                .flatten();
            // A paragraph also shows the markers of its notes. The node of
            // the note comes later and takes their place.
            for conflict in marked.take_while(|conflict| conflict.number == number) {
                let mut address = node_address(&nodes, &names, index as u32);
                if let Some(step) = &step {
                    address = address.then(step.clone());
                }
                conflict.address = Some(address);
            }
        }
    }
}
