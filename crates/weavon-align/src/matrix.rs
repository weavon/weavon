//! The clauses of many documents, side by side.
//!
//! [`clause_matrix`] reads the headings and the numbered clauses of each
//! document, for example of twenty contracts. It puts the clauses with the
//! same subject in one row. A clause pairs by its title and its text, so a
//! new number, a new title or a new place in the document does not break a
//! row. The first document that has a clause is the reference of its row.
//!
//! ```
//! use weavon_align::matrix::{MatrixOptions, clause_matrix};
//! use weavon_ast::{Attr, Block, Inline, Pandoc};
//!
//! let doc = |titles: &[&str]| Pandoc {
//!     meta: Default::default(),
//!     blocks: titles
//!         .iter()
//!         .map(|title| Block::header(1, Attr::default(), vec![Inline::Str((*title).into())]))
//!         .collect(),
//! };
//! let (a, b) = (doc(&["Payment", "Liability"]), doc(&["Liability"]));
//! let sources = [("a.docx", &a), ("b.docx", &b)];
//! let matrix = clause_matrix(&sources, &MatrixOptions::default(), &mut || true)?;
//! assert_eq!(matrix.rows.len(), 2);
//! assert_eq!(matrix.rows[0].missing().collect::<Vec<_>>(), [1]);
//! # Ok::<(), weavon_align::CompareError>(())
//! ```

use weavon_ast::align::Budget;
use weavon_ast::json::JsonWriter;
use weavon_ast::slicing::SliceExt as _;
use weavon_ast::{
    Block, Cell, ColSpec, Inline, Pandoc, Row, SortColdFn as _, Table, TableBody, TableHead,
};

use crate::address::Address;
use crate::compare::{CompareError, CompareLimits, cap, checked_nodes, fold, not_cancelled};
use crate::outline::{Clause, outline};
use crate::similar::{Bag, Rarity};

/// The clauses of a row that a new clause is compared with.
const MAX_SAMPLES: usize = 4;
/// The rows that a clause keeps as candidates.
const MAX_CANDIDATES: usize = 16;
const SAME_PARENT_SCORE: u32 = 60;

/// The settings of [`clause_matrix`].
#[derive(Debug, Clone, Copy, Default)]
pub struct MatrixOptions {
    /// The caps of the comparison.
    pub limits: CompareLimits,
}

/// A clause of one document.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClauseCell {
    /// The place of the clause.
    pub address: Address,
    /// The number of the clause, for example `4.2`.
    pub number: Option<String>,
    /// The title of the clause, with no number.
    pub title: String,
    /// The text under the title, up to the next clause.
    pub text: String,
    /// `true` when the title and the text are equal to the reference. The
    /// case of the letters, the spaces and the punctuation do not count.
    pub same: bool,
    /// The part of the words that the clause shares with the reference, in
    /// percent.
    pub similarity: u32,
}

/// The clauses with one subject.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClauseRow {
    /// The level of the clause in the reference. 0 is the text before the
    /// first clause.
    pub level: i64,
    /// The number of the clause in the reference.
    pub number: Option<String>,
    /// The title of the clause in the reference.
    pub title: String,
    /// The index of the first document that has the clause.
    pub reference: usize,
    /// One cell for each document. `None` means that the document has no
    /// such clause.
    pub cells: Vec<Option<ClauseCell>>,
}

impl ClauseRow {
    /// The documents that do not have the clause.
    pub fn missing(&self) -> impl Iterator<Item = usize> {
        let cells = self.cells.iter().enumerate();
        cells.filter_map(|(index, cell)| cell.is_none().then_some(index))
    }
}

/// The clauses of many documents. See [`clause_matrix`].
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClauseMatrix {
    /// The names of the documents.
    pub documents: Vec<String>,
    /// The rows, in the order of the first document. A clause that the first
    /// document does not have follows the clause before it in its document.
    pub rows: Vec<ClauseRow>,
    /// `false` when the step cap ended the search for pairs. A clause can
    /// then have a row of its own.
    pub complete: bool,
}

struct Item {
    clause: Clause,
    /// The index of the clause that contains this clause.
    parent: Option<usize>,
    depth: usize,
    title: String,
    title_bag: Bag,
    body: String,
    body_bag: Bag,
}

struct RowState {
    parent: Option<usize>,
    /// The document and the clause of each cell.
    cells: Vec<(usize, usize)>,
    next_row: Option<usize>,
}

/// Puts the clauses of `documents` in rows. Each document has a name for
/// the output. `check` runs at regular intervals, and the work stops when it
/// returns `false`.
///
/// # Errors
///
/// There are too many documents or clauses for [`CompareLimits`], a document
/// is too large, or `check` stopped the work.
pub fn clause_matrix(
    documents: &[(&str, &Pandoc)],
    options: &MatrixOptions,
    check: &mut dyn FnMut() -> bool,
) -> Result<ClauseMatrix, CompareError> {
    let limits = &options.limits;
    cap("documents", documents.len(), limits.max_documents)?;
    let mut nodes = 0usize;
    let mut bytes = 0usize;
    let mut budget = Budget::new(limits.max_steps, check);
    let mut items: Vec<Vec<Item>> = Vec::with_capacity(documents.len());
    for (_, doc) in documents {
        not_cancelled(&mut budget)?;
        nodes = nodes.saturating_add(checked_nodes(doc, limits)?.len());
        cap("blocks", nodes, limits.max_nodes)?;
        let clauses = outline(doc);
        bytes += clauses
            .iter()
            .map(|clause| clause.text.len())
            .sum::<usize>();
        cap("bytes of text", bytes, limits.max_text_bytes)?;
        items.push(make_items(clauses, &mut budget));
    }
    let all = items.iter().flatten();
    let rarity = Rarity::new(all.flat_map(|item| [&item.title_bag, &item.body_bag]));
    let mut table = Rows {
        items: &items,
        rarity: &rarity,
        rows: Vec::new(),
        first_row: None,
        max_cells: limits.max_nodes,
    };
    for document in 0..documents.len() {
        table.add(document, &mut budget)?;
        not_cancelled(&mut budget)?;
    }
    let rows = table.finish(&mut budget);
    Ok(ClauseMatrix {
        documents: documents.iter().map(|(name, _)| (*name).into()).collect(),
        rows,
        complete: !budget.is_empty(),
    })
}

fn make_items(clauses: Vec<Clause>, budget: &mut Budget<'_>) -> Vec<Item> {
    let mut open: Vec<(i64, usize)> = Vec::new();
    let mut out = Vec::with_capacity(clauses.len());
    for (index, clause) in clauses.into_iter().enumerate() {
        while open.last().is_some_and(|(level, _)| *level >= clause.level) {
            open.pop();
        }
        out.push(Item {
            parent: open.last().map(|(_, parent)| *parent),
            depth: open.len(),
            title: fold(&clause.title),
            title_bag: Bag::of_text(&clause.title, budget),
            body: fold(&clause.text),
            body_bag: Bag::of_text(&clause.text, budget),
            clause,
        });
        if let Some(item) = out.last().filter(|item| item.clause.level > 0) {
            open.push((item.clause.level, index));
        }
    }
    out
}

struct Rows<'m> {
    items: &'m [Vec<Item>],
    rarity: &'m Rarity,
    rows: Vec<RowState>,
    first_row: Option<usize>,
    max_cells: usize,
}

struct Candidate {
    score: u32,
    clause: usize,
    row: usize,
}

impl Rows<'_> {
    fn item(&self, document: usize, clause: usize) -> &Item {
        self.items.at(document).at(clause)
    }

    fn add(&mut self, document: usize, budget: &mut Budget<'_>) -> Result<(), CompareError> {
        let items = self.items.at(document);
        let known = self.rows.len();
        let mut row_of: Vec<Option<usize>> = vec![None; items.len()];
        let depths = items.iter().map(|item| item.depth + 1).max().unwrap_or(0);
        // The clauses that contain others come first, so that a clause can
        // prefer the row under the row of its parent.
        for depth in 0..depths {
            let mut candidates: Vec<Candidate> = Vec::new();
            for (clause, item) in items.iter().enumerate().filter(|(_, i)| i.depth == depth) {
                let parent = item.parent.and_then(|parent| row_of.copy_at(parent));
                let mut found = self.candidates(clause, item, parent, known, budget);
                found.sort_cold_fn(|a, b| {
                    (std::cmp::Reverse(a.score), a.row).cmp(&(std::cmp::Reverse(b.score), b.row))
                });
                found.truncate(MAX_CANDIDATES);
                candidates.extend(found);
            }
            candidates.sort_cold_fn(|a, b| {
                (std::cmp::Reverse(a.score), a.row, a.clause).cmp(&(
                    std::cmp::Reverse(b.score),
                    b.row,
                    b.clause,
                ))
            });
            for Candidate { clause, row, .. } in candidates {
                let cells = &mut self.rows.at_mut(row).cells;
                let is_free = cells.last().is_none_or(|(last, _)| *last != document);
                if is_free && row_of.at(clause).is_none() {
                    *row_of.at_mut(clause) = Some(row);
                    cells.push((document, clause));
                }
            }
        }
        let mut before: Option<usize> = None;
        for clause in 0..items.len() {
            if row_of.at(clause).is_none() {
                let row = self.rows.len();
                cap(
                    "cells of the matrix",
                    (row + 1).saturating_mul(self.items.len()),
                    self.max_cells,
                )?;
                let after = match before {
                    Some(before) => &mut self.rows.at_mut(before).next_row,
                    None => &mut self.first_row,
                };
                let next_row = after.replace(row);
                let parent = items.at(clause).parent;
                self.rows.push(RowState {
                    parent: parent.and_then(|parent| row_of.copy_at(parent)),
                    cells: vec![(document, clause)],
                    next_row,
                });
                *row_of.at_mut(clause) = Some(row);
            }
            before = row_of.copy_at(clause);
        }
        Ok(())
    }

    /// The rows of the documents before this one that can take the clause.
    fn candidates(
        &self,
        clause: usize,
        item: &Item,
        parent: Option<usize>,
        known: usize,
        budget: &mut Budget<'_>,
    ) -> Vec<Candidate> {
        let mut out = Vec::new();
        for (row, state) in self.rows.iter().enumerate().take(known) {
            if !budget.spend(1) {
                break;
            }
            let mut best = None;
            for &(document, clause) in state.cells.iter().take(MAX_SAMPLES) {
                best = best.max(self.score(item, self.item(document, clause), budget));
            }
            if let Some(score) = best {
                let same_parent = parent.is_some() && parent == state.parent;
                let score = score + if same_parent { SAME_PARENT_SCORE } else { 0 };
                out.push(Candidate { score, clause, row });
            }
        }
        out
    }

    /// The score of two clauses with the same subject.
    fn score(&self, a: &Item, b: &Item, budget: &mut Budget<'_>) -> Option<u32> {
        let title = if a.title == b.title {
            100
        } else {
            self.rarity.percent(&a.title_bag, &b.title_bag, budget)
        };
        let body = self.rarity.percent(&a.body_bag, &b.body_bag, budget);
        let has_body = !a.body.is_empty() && !b.body.is_empty();
        let body = if has_body { body } else { 0 };
        let is_same = if a.title.is_empty() || b.title.is_empty() {
            has_body && body >= 45
        } else {
            title >= 75 || body >= 65 || title >= 40 && title + body >= 110
        };
        let same_number = a.clause.number.is_some() && a.clause.number == b.clause.number;
        let same_level = a.clause.level == b.clause.level;
        let hints = if same_number { 20 } else { 0 } + if same_level { 10 } else { 0 };
        is_same.then_some(2 * title + 2 * body + hints)
    }

    fn finish(self, budget: &mut Budget<'_>) -> Vec<ClauseRow> {
        let mut out = Vec::with_capacity(self.rows.len());
        let mut next = self.first_row;
        while let Some(row) = next {
            let state = self.rows.at(row);
            next = state.next_row;
            let Some(&(document, clause)) = state.cells.first() else {
                continue;
            };
            let reference = self.item(document, clause);
            let mut cells = vec![None; self.items.len()];
            for &(document, clause) in &state.cells {
                let item = self.item(document, clause);
                let same = item.title == reference.title && item.body == reference.body;
                let bags = |item: &Item| Bag::union([&item.title_bag, &item.body_bag]);
                let similarity = if same {
                    100
                } else {
                    let percent = self.rarity.percent(&bags(item), &bags(reference), budget);
                    percent.min(99)
                };
                *cells.at_mut(document) = Some(ClauseCell {
                    address: item.clause.address.clone(),
                    number: item.clause.number.clone(),
                    title: item.clause.title.clone(),
                    text: item.clause.text.clone(),
                    same,
                    similarity,
                });
            }
            out.push(ClauseRow {
                level: reference.clause.level,
                number: reference.clause.number.clone(),
                title: reference.clause.title.clone(),
                reference: document,
                cells,
            });
        }
        out
    }
}

impl ClauseMatrix {
    /// The matrix as JSON, with the schema `weavon-clause-matrix/1`.
    pub fn to_json(&self, indent: Option<usize>) -> String {
        let mut writer = indent.map_or_else(JsonWriter::new, JsonWriter::pretty);
        writer.object(|w| {
            w.field_str("schema", "weavon-clause-matrix/1")
                .field_str("schema_version", "1.0");
            w.field_bool("complete", self.complete);
            w.field("documents", |w| {
                w.array(|w| {
                    for name in &self.documents {
                        w.item_str(name);
                    }
                });
            });
            w.field("rows", |w| {
                w.array(|w| {
                    for row in &self.rows {
                        w.item(|w| row.write(w));
                    }
                });
            });
        });
        writer.into_string()
    }

    /// The matrix as a table with one row for each clause and one column for
    /// each document. A cell has the number of the clause in the document,
    /// or its address when it has no number. A percentage follows when the
    /// clause differs from the reference. An empty cell means that the
    /// document does not have the clause.
    pub fn to_table(&self) -> Block {
        let cell = |text: &str| {
            let mut inlines = Vec::new();
            for word in text.split_whitespace() {
                if !inlines.is_empty() {
                    inlines.push(Inline::Space);
                }
                inlines.push(Inline::Str(word.into()));
            }
            let content = (!inlines.is_empty()).then_some(Block::Plain(inlines));
            Cell {
                content: content.into_iter().collect(),
                ..Cell::default()
            }
        };
        let mut rows = Vec::with_capacity(self.rows.len());
        for row in &self.rows {
            let label = [row.number.as_deref().unwrap_or(""), &row.title].join(" ");
            let mut out = Row::default();
            out.cells.push(cell(label.trim()));
            for clause in &row.cells {
                out.cells.push(match clause {
                    None => cell(""),
                    Some(clause) => {
                        let place = clause.number.clone();
                        let place = place.unwrap_or_else(|| clause.address.to_string());
                        if clause.same {
                            cell(&place)
                        } else {
                            cell(&format!("{place} ({} %)", clause.similarity))
                        }
                    }
                });
            }
            rows.push(out);
        }
        let mut head = Row::default();
        head.cells.push(cell("Clause"));
        for document in &self.documents {
            head.cells.push(cell(document));
        }
        Block::Table(Box::new(Table {
            col_specs: vec![ColSpec::default(); self.documents.len() + 1].into(),
            bodies: vec![TableBody {
                body: rows,
                ..TableBody::default()
            }],
            head: TableHead {
                rows: vec![head],
                ..TableHead::default()
            },
            ..Table::default()
        }))
    }
}

impl ClauseRow {
    fn write(&self, w: &mut JsonWriter) {
        w.object(|w| {
            w.field_u64("level", u64::try_from(self.level).unwrap_or(0));
            w.field_opt_str("number", self.number.as_deref());
            w.field_str("title", &self.title);
            w.field_u64("reference", self.reference as u64);
            w.field("cells", |w| {
                w.array(|w| {
                    for cell in &self.cells {
                        w.item(|w| match cell {
                            Some(cell) => cell.write(w),
                            None => {
                                w.null();
                            }
                        });
                    }
                });
            });
        });
    }
}

impl ClauseCell {
    fn write(&self, w: &mut JsonWriter) {
        w.object(|w| {
            w.field_str("address", &self.address.to_string());
            w.field_opt_str("number", self.number.as_deref());
            w.field_str("title", &self.title);
            w.field_str("status", if self.same { "same" } else { "changed" });
            w.field_u64("similarity_percent", self.similarity.into());
            w.field_str("text", &self.text);
        });
    }
}
