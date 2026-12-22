//! The changes between two documents, as records.
//!
//! [`diff`] compares two document trees and gives one [`Change`] for each
//! change: a block, a heading, a list item, a table row, a table column, a
//! table cell, a metadata value, or a range of words in a paragraph. Each
//! change has its type, its address in the old and in the new document, and
//! the old and the new text. The order and the bytes of [`DocDiff::to_json`]
//! depend only on the two documents and the options.
//!
//! # Moves
//!
//! A deleted block and an inserted block that share most of their words are
//! one move: a `move_from` record and a `move_to` record with the same
//! [`Change::move_id`]. A block with fewer than 3 different words is never a
//! move. Blocks that move together have one identifier. List items, table
//! rows, table columns and runs of 4 or more words move in the same way. An
//! edit in a moved block follows its `move_to` record.
//!
//! # Table cells
//!
//! Rows and columns align first, so an inserted column gives one record and
//! not one for each row. A changed cell gives one record with a
//! [`CellChange`], which tells an edited formula from a new result of the
//! same formula. [`DiffOptions::formula`] reads the formula of a cell.
//!
//! ```
//! use weavon_align::doc_diff::{ChangeType, DiffOptions, diff};
//! use weavon_ast::{Block, Inline, Pandoc};
//!
//! let doc = |days: &str| Pandoc {
//!     meta: Default::default(),
//!     blocks: vec![Block::Para(vec![
//!         Inline::Str("Pay".into()),
//!         Inline::Space,
//!         Inline::Str("within".into()),
//!         Inline::Space,
//!         Inline::Str(days.into()),
//!         Inline::Space,
//!         Inline::Str("days".into()),
//!     ])],
//! };
//! let changes = diff(&doc("30"), &doc("45"), &DiffOptions::default(), &mut || true)?;
//! let change = &changes.changes[0];
//! assert_eq!(change.change_type, ChangeType::Replace);
//! assert_eq!(change.old_text.as_deref(), Some("30"));
//! assert_eq!(change.address_a.as_ref().unwrap().to_string(), "b1@11-13");
//! # Ok::<(), weavon_align::CompareError>(())
//! ```

mod json;
mod moves;
mod table;
mod text;
mod tree;

use weavon_ast::align::Budget;
use weavon_ast::{Cell, Pandoc};

use crate::address::Address;
use crate::compare::{CompareError, CompareLimits, checked_nodes, not_cancelled};
use crate::digest::SemanticDigest;
use crate::outline::outline;

/// What happened to a part of a document.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ChangeType {
    /// Only the new document has the part.
    Insert,
    /// Only the old document has the part.
    Delete,
    /// The new part takes the place of the old part.
    Replace,
    /// The markup, the attributes or a link target differ. A change of the
    /// text has a record of its own.
    Format,
    /// The old place of a part that moved.
    MoveFrom,
    /// The new place of a part that moved.
    MoveTo,
}

impl ChangeType {
    /// The name in the JSON output.
    pub fn name(self) -> &'static str {
        match self {
            Self::Insert => "insert",
            Self::Delete => "delete",
            Self::Replace => "replace",
            Self::Format => "format",
            Self::MoveFrom => "move_from",
            Self::MoveTo => "move_to",
        }
    }
}

/// The part of a document that a change is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Unit {
    /// A block that is not a heading.
    Block,
    /// A heading.
    Heading,
    /// An item of a list.
    Item,
    /// A table row.
    Row,
    /// A table column.
    Column,
    /// A table cell.
    Cell,
    /// A range of the text of a leaf.
    Text,
    /// A metadata value.
    Meta,
}

impl Unit {
    /// The name in the JSON output.
    pub fn name(self) -> &'static str {
        match self {
            Self::Block => "block",
            Self::Heading => "heading",
            Self::Item => "item",
            Self::Row => "row",
            Self::Column => "column",
            Self::Cell => "cell",
            Self::Text => "text",
            Self::Meta => "meta",
        }
    }
}

/// What changed in a table cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CellEdit {
    /// The shown value changed. Neither side has a formula, or the formula
    /// is the same and gives a new result.
    Value,
    /// The formula changed, and the shown value did not.
    Formula,
    /// The formula and the shown value changed.
    FormulaAndValue,
    /// A typed value replaced a formula.
    FormulaToValue,
    /// A formula replaced a typed value.
    ValueToFormula,
}

impl CellEdit {
    /// The name in the JSON output.
    pub fn name(self) -> &'static str {
        match self {
            Self::Value => "value",
            Self::Formula => "formula",
            Self::FormulaAndValue => "formula_and_value",
            Self::FormulaToValue => "formula_to_value",
            Self::ValueToFormula => "value_to_formula",
        }
    }
}

/// The formulas of a changed table cell. The shown values are the texts of
/// the [`Change`].
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct CellChange {
    /// What changed.
    pub edit: CellEdit,
    /// The old formula.
    pub old_formula: Option<String>,
    /// The new formula.
    pub new_formula: Option<String>,
}

/// One change between two documents.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    /// What happened.
    pub change_type: ChangeType,
    /// The part that changed.
    pub unit: Unit,
    /// The place in the old document. `None` for an inserted part, except
    /// for inserted words, which have the empty range where they go. Inserted
    /// words next to words that moved also have `None`.
    pub address_a: Option<Address>,
    /// The place in the new document. `None` for a deleted part, except for
    /// deleted words, which have the empty range where they were. Deleted
    /// words next to words that moved also have `None`.
    pub address_b: Option<Address>,
    /// The old text.
    pub old_text: Option<String>,
    /// The new text.
    pub new_text: Option<String>,
    /// The old markup of a [`ChangeType::Format`] change, for example
    /// `strong`, `heading 2` or the target of a link.
    pub format_a: Option<String>,
    /// The new markup of a [`ChangeType::Format`] change.
    pub format_b: Option<String>,
    /// The heading or the clause above the old place.
    pub section_a: Option<String>,
    /// The heading or the clause above the new place.
    pub section_b: Option<String>,
    /// The identifier that the records of one move share.
    pub move_id: Option<u32>,
    /// The formulas of a changed table cell.
    pub cell: Option<CellChange>,
}

impl Change {
    fn new(change_type: ChangeType, unit: Unit) -> Self {
        Self {
            change_type,
            unit,
            address_a: None,
            address_b: None,
            old_text: None,
            new_text: None,
            format_a: None,
            format_b: None,
            section_a: None,
            section_b: None,
            move_id: None,
            cell: None,
        }
    }
}

/// The settings of [`diff`].
#[derive(Debug, Clone, Copy)]
pub struct DiffOptions {
    /// Reads the formula of a table cell. The default is [`cell_formula`].
    pub formula: fn(&Cell) -> Option<&str>,
    /// The caps of the comparison.
    pub limits: CompareLimits,
}

impl Default for DiffOptions {
    fn default() -> Self {
        Self {
            formula: cell_formula,
            limits: CompareLimits::default(),
        }
    }
}

/// The value of the attribute `formula` or `data-formula` of a table cell.
pub fn cell_formula(cell: &Cell) -> Option<&str> {
    cell.attr
        .attributes
        .iter()
        .find(|(name, _)| name == "formula" || name == "data-formula")
        .map(|(_, value)| value.as_str())
}

/// The changes between two documents.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocDiff {
    /// The changes in the order of the documents: metadata first, then the
    /// blocks. A deleted part comes before the part that follows it.
    pub changes: Vec<Change>,
    /// The digest of the old document.
    pub digest_a: SemanticDigest,
    /// The digest of the new document.
    pub digest_b: SemanticDigest,
    /// `false` when the step cap ended the search for pairs. The records
    /// are still correct, but a changed part can be a deletion and an
    /// insertion.
    pub complete: bool,
}

/// Compares two documents. `check` runs at regular intervals, and the work
/// stops when it returns `false`.
///
/// # Errors
///
/// A document is above a cap of [`CompareLimits`], or `check` stopped the
/// work.
pub fn diff(
    old: &Pandoc,
    new: &Pandoc,
    options: &DiffOptions,
    check: &mut dyn FnMut() -> bool,
) -> Result<DocDiff, CompareError> {
    let old_nodes = checked_nodes(old, &options.limits)?;
    let new_nodes = checked_nodes(new, &options.limits)?;
    let mut budget = Budget::new(options.limits.max_steps, check);
    not_cancelled(&mut budget)?;
    let old_side = tree::Side::new(old, old_nodes, &options.limits, &mut budget)?;
    let new_side = tree::Side::new(new, new_nodes, &options.limits, &mut budget)?;
    let mut changes = tree::Differ::new(&old_side, &new_side, options.formula, &mut budget).run();
    not_cancelled(&mut budget)?;
    let complete = !budget.is_empty();
    let old_sections = sections(old);
    let new_sections = sections(new);
    for change in &mut changes {
        change.section_a = section_of(&old_sections, change.address_a.as_ref());
        change.section_b = section_of(&new_sections, change.address_b.as_ref());
    }
    Ok(DocDiff {
        changes,
        digest_a: SemanticDigest::of(old),
        digest_b: SemanticDigest::of(new),
        complete,
    })
}

fn sections(doc: &Pandoc) -> Vec<(u32, String)> {
    outline(doc)
        .into_iter()
        .filter(|clause| clause.level > 0)
        .filter_map(|clause| Some((clause.address.top_block()?, clause.label())))
        .collect()
}

fn section_of(sections: &[(u32, String)], address: Option<&Address>) -> Option<String> {
    let block = address?.top_block()?;
    let after = sections.partition_point(|(start, _)| *start <= block);
    let (_, label) = sections.get(after.checked_sub(1)?)?;
    Some(label.clone())
}
