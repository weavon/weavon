//! The address of a change in one document.

use std::fmt;
use std::ops::Range;

use weavon_ast::slicing::SliceExt as _;
use weavon_ast::{MetaValue, Pandoc, Text};
use weavon_scene::tree::{NodeRef, Slot, TreeNode, children};

/// One step of an [`Address`]. Each index counts from 0.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Step {
    /// A block of the document or of its container.
    Block(u32),
    /// An item of a list.
    Item(u32),
    /// A row of a table, in the order head, bodies, foot.
    Row(u32),
    /// A grid column of a table.
    Column(u32),
    /// A cell of a table.
    Cell {
        /// The row, in the order head, bodies, foot.
        row: u32,
        /// The index in the cells of the row.
        cell: u32,
    },
    /// The caption of a table or a figure.
    Caption,
    /// The term of a definition list item.
    Term,
    /// A definition of a definition list item.
    Definition(u32),
    /// The body of a note of a paragraph.
    Note(u32),
    /// A metadata value.
    Meta(Text),
}

/// The place of a block, a row, a cell or a text range in a document.
///
/// [`Display`](fmt::Display) counts from 1. A top-level block is `b12`, the
/// block locator of ADR 0002. Deeper steps follow after a `/`, for example
/// `b5/r2c3` for a table cell and `b7/i2/b1` for a block of a list item. A
/// character range of the text of a leaf is `b12@5-9`, from 0, with the end
/// after the last character.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Address {
    steps: Vec<Step>,
    span: Option<Range<u32>>,
}

impl Address {
    pub(crate) fn new(steps: Vec<Step>) -> Self {
        Self { steps, span: None }
    }

    pub(crate) fn then(mut self, step: Step) -> Self {
        self.steps.push(step);
        self
    }

    pub(crate) fn with_span(mut self, span: Range<u32>) -> Self {
        self.span = Some(span);
        self
    }

    /// The steps from the document to the place.
    pub fn steps(&self) -> &[Step] {
        &self.steps
    }

    /// The characters of the text of the leaf, for a change inside a leaf.
    pub fn span(&self) -> Option<Range<u32>> {
        self.span.clone()
    }

    /// The index of the top-level block that holds the place, from 0.
    pub fn top_block(&self) -> Option<u32> {
        match self.steps.first() {
            Some(Step::Block(index)) => Some(*index),
            _ => None,
        }
    }
}

impl fmt::Display for Address {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (index, step) in self.steps.iter().enumerate() {
            if index > 0 {
                f.write_str("/")?;
            }
            match step {
                Step::Block(n) => write!(f, "b{}", n + 1),
                Step::Item(n) => write!(f, "i{}", n + 1),
                Step::Row(n) => write!(f, "r{}", n + 1),
                Step::Column(n) => write!(f, "c{}", n + 1),
                Step::Cell { row, cell } => write!(f, "r{}c{}", row + 1, cell + 1),
                Step::Caption => f.write_str("caption"),
                Step::Term => f.write_str("term"),
                Step::Definition(n) => write!(f, "d{}", n + 1),
                Step::Note(n) => write!(f, "n{}", n + 1),
                Step::Meta(name) => write!(f, "meta:{name}"),
            }?;
        }
        if let Some(span) = &self.span {
            write!(f, "@{}-{}", span.start, span.end)?;
        }
        Ok(())
    }
}

/// The key of each meta value that has one, by node index.
pub(crate) fn meta_names<'t>(doc: &'t Pandoc, nodes: &[TreeNode<'t>]) -> Vec<Option<&'t Text>> {
    let mut names = vec![None; nodes.len()];
    let roots = (0..nodes.len() as u32).filter(|&i| {
        let node = nodes.at(i as usize);
        node.parent.is_none() && matches!(node.slot, Slot::Meta { .. })
    });
    for (node, name) in roots.zip(doc.meta.0.keys()) {
        *names.at_mut(node as usize) = Some(name);
    }
    for (index, node) in nodes.iter().enumerate() {
        if let NodeRef::Meta(MetaValue::MetaMap(map)) = node.node {
            for (child, name) in children(nodes, index as u32).zip(map.keys()) {
                *names.at_mut(child as usize) = Some(name);
            }
        }
    }
    names
}

pub(crate) fn node_address(nodes: &[TreeNode<'_>], names: &[Option<&Text>], index: u32) -> Address {
    let mut steps = Vec::new();
    let mut at = Some(index);
    while let Some(index) = at {
        let node = nodes.at(index as usize);
        if matches!(node.node, NodeRef::Block(_)) {
            steps.push(Step::Block(node.index));
        }
        match node.slot {
            Slot::Item { item } => steps.push(Step::Item(item)),
            Slot::Cell { row, col } => steps.push(Step::Cell { row, cell: col }),
            Slot::Caption => steps.push(Step::Caption),
            Slot::Term { item } => steps.extend([Step::Term, Step::Item(item)]),
            Slot::Definition { item, def } => {
                steps.extend([Step::Definition(def), Step::Item(item)]);
            }
            Slot::Note { note } => steps.push(Step::Note(note)),
            Slot::Meta { .. } => {
                let name = names.copy_at(index as usize).cloned().unwrap_or_default();
                steps.push(Step::Meta(name));
            }
            _ => {}
        }
        at = node.parent;
    }
    steps.reverse();
    Address::new(steps)
}
