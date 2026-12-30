//! The tables and paragraphs that the checker reads.

use std::fmt;

use crate::classify::{ColumnProfile, classify_columns, non_additive_rows, unit_in_label};
use crate::fixed::Interval;
use crate::number::{CellValue, Mark, NumberStyle, Printed, detect_style, parse_cell};
use crate::period::Mentions;
use crate::unit::Unit;
use crate::words::{Label, words};

/// The document that the numbers come from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Revision {
    pub(crate) source_id: String,
    pub(crate) digest: String,
    pub(crate) segmentation_version: String,
}

/// Why a [`Revision`] or a [`Place`] cannot be written as a locator.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum InputError {
    /// The source name is empty, or has `#` or a control character.
    SourceId(String),
    /// The digest is not 64 lower-case hexadecimal digits.
    Digest(String),
    /// The segmentation version is empty.
    SegmentationVersion,
    /// The sheet name is empty or has a character that Excel forbids.
    SheetName(String),
    /// A page, block, row or column number is zero or too large.
    Position,
}

impl fmt::Display for InputError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            InputError::SourceId(name) => write!(f, "{name:?} cannot be a source name"),
            InputError::Digest(digest) => write!(f, "{digest:?} is not a SHA-256 digest"),
            InputError::SegmentationVersion => f.write_str("the segmentation version is empty"),
            InputError::SheetName(name) => write!(f, "{name:?} cannot be a sheet name"),
            InputError::Position => f.write_str("a position is zero or too large"),
        }
    }
}

impl std::error::Error for InputError {}

impl Revision {
    /// Names a document by its file name and the SHA-256 digest of its bytes.
    ///
    /// # Errors
    ///
    /// Returns an [`InputError`] when a part cannot be written in a locator.
    pub fn new(
        source_id: &str,
        digest: &str,
        segmentation_version: &str,
    ) -> Result<Self, InputError> {
        if source_id.is_empty() || source_id.contains(|c: char| c == '#' || c.is_ascii_control()) {
            return Err(InputError::SourceId(source_id.to_owned()));
        }
        let is_hex = |byte: u8| matches!(byte, b'0'..=b'9' | b'a'..=b'f');
        if digest.len() != 64 || !digest.bytes().all(is_hex) {
            return Err(InputError::Digest(digest.to_owned()));
        }
        if segmentation_version.is_empty() {
            return Err(InputError::SegmentationVersion);
        }
        Ok(Self {
            source_id: source_id.to_owned(),
            digest: digest.to_owned(),
            segmentation_version: segmentation_version.to_owned(),
        })
    }
}

/// Where a table or a paragraph is in the document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place(PlaceKind);

#[derive(Debug, Clone, PartialEq, Eq)]
enum PlaceKind {
    Block { page: u32, block: u32 },
    DocumentBlock { block: u32 },
    Sheet { name: String, row: u32, column: u32 },
}

const EXCEL_ROWS: u32 = 1_048_576;
const EXCEL_COLUMNS: u32 = 16_384;

impl Place {
    /// A block on a page. Both numbers start at 1.
    ///
    /// # Errors
    ///
    /// Returns [`InputError::Position`] when a number is zero.
    pub fn block(page: u32, block: u32) -> Result<Self, InputError> {
        if page == 0 || block == 0 {
            return Err(InputError::Position);
        }
        Ok(Self(PlaceKind::Block { page, block }))
    }

    /// A block in an unpaged document, starting at 1.
    ///
    /// # Errors
    ///
    /// Returns [`InputError::Position`] when `block` is zero.
    pub fn document_block(block: u32) -> Result<Self, InputError> {
        if block == 0 {
            return Err(InputError::Position);
        }
        Ok(Self(PlaceKind::DocumentBlock { block }))
    }

    /// A workbook sheet. `row` and `column` are the position of the label of
    /// the first body row, and both start at 1.
    ///
    /// # Errors
    ///
    /// Returns an [`InputError`] when the name or the position is not valid.
    pub fn sheet(name: &str, row: u32, column: u32) -> Result<Self, InputError> {
        let is_forbidden = |c: char| {
            c.is_ascii_control() || matches!(c, '\\' | '/' | '?' | '*' | '[' | ']' | ':' | '#')
        };
        if name.is_empty() || name.contains(is_forbidden) {
            return Err(InputError::SheetName(name.to_owned()));
        }
        if !(1..=EXCEL_ROWS).contains(&row) || !(1..=EXCEL_COLUMNS).contains(&column) {
            return Err(InputError::Position);
        }
        Ok(Self(PlaceKind::Sheet {
            name: name.to_owned(),
            row,
            column,
        }))
    }

    pub(crate) fn locator(&self, source_id: &str, cell: Option<(usize, usize)>) -> String {
        match &self.0 {
            PlaceKind::Block { page, block } => format!("{source_id}#p{page}/b{block}"),
            PlaceKind::DocumentBlock { block } => format!("{source_id}#b{block}"),
            PlaceKind::Sheet { name, row, column } => {
                let (down, right) = cell.unwrap_or_default();
                let letters = column_letters(*column as usize + right);
                format!("{source_id}#{name}/{letters}{}", *row as usize + down)
            }
        }
    }

    pub(crate) fn is_sheet(&self) -> bool {
        matches!(self.0, PlaceKind::Sheet { .. })
    }

    fn holds(&self, rows: usize, columns: usize) -> bool {
        match &self.0 {
            PlaceKind::Block { .. } | PlaceKind::DocumentBlock { .. } => true,
            PlaceKind::Sheet { row, column, .. } => {
                *row as usize + rows <= EXCEL_ROWS as usize + 1
                    && *column as usize + columns <= EXCEL_COLUMNS as usize + 1
            }
        }
    }
}

fn column_letters(mut column: usize) -> String {
    let mut letters = Vec::new();
    while column > 0 {
        let digit = u8::try_from((column - 1) % 26).unwrap_or_default();
        letters.push(char::from(b'A' + digit));
        column = (column - 1) / 26;
    }
    letters.iter().rev().collect()
}

/// A header cell and the columns below it. Column 0 holds the row labels.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeaderCell {
    /// The printed text.
    pub text: String,
    /// The first column that the cell covers.
    pub first_column: usize,
    /// How many columns the cell covers, or `None` when the source does not
    /// say. PDF text gives no spans, so a centred header can cover the blank
    /// columns on both sides of it.
    pub span: Option<usize>,
}

/// A body row.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Row {
    /// The text of the label column.
    pub label: String,
    /// The indent level of the label, in any unit that grows to the right.
    pub indent: usize,
    /// Whether a line is drawn above the numbers of the row.
    pub rule_above: bool,
    /// The cells after the label column.
    pub cells: Vec<String>,
}

/// A note below a table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note {
    /// The mark that ties the note to a label, for example `3`.
    pub mark: Option<String>,
    /// The text of the note.
    pub text: String,
}

/// A table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Table {
    /// Where the table is.
    pub place: Place,
    /// The caption and the unit line, for example `(Millions of dollars)`.
    pub title: String,
    /// The header rows from top to bottom.
    pub header: Vec<Vec<HeaderCell>>,
    /// The body rows.
    pub rows: Vec<Row>,
    /// The notes below the table.
    pub notes: Vec<Note>,
}

/// A paragraph.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Passage {
    /// Where the paragraph is.
    pub place: Place,
    /// Its text.
    pub text: String,
}

/// The input of [`crate::check`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Document {
    /// The document that holds the tables and paragraphs.
    pub revision: Revision,
    /// Its tables.
    pub tables: Vec<Table>,
    /// Its paragraphs.
    pub passages: Vec<Passage>,
}

/// A table with each number read and each column classified.
pub(crate) struct Grid<'t> {
    pub(crate) table: &'t Table,
    pub(crate) columns: Vec<ColumnProfile>,
    pub(crate) rows: Vec<GridRow>,
}

pub(crate) struct GridRow {
    pub(crate) label: Label,
    pub(crate) period: Mentions,
    pub(crate) values: Vec<CellValue>,
    /// The unit that the label itself names.
    pub(crate) own_unit: Option<String>,
    /// The labels of the rows above that this row is part of, then its own.
    pub(crate) path: Vec<String>,
    pub(crate) occurrence: usize,
    /// Whether the row or its section heading marks rates, percent changes, or error margins.
    pub(crate) is_non_additive: bool,
}

impl GridRow {
    pub(crate) fn has_values(&self) -> bool {
        self.values
            .iter()
            .any(|value| !matches!(value, CellValue::Blank))
    }

    pub(crate) fn value(&self, column: usize) -> CellValue {
        self.values.get(column).copied().unwrap_or(CellValue::Blank)
    }
}

/// A cell value in the units of its column.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Reading {
    pub(crate) interval: Interval,
    pub(crate) unit: Unit,
    pub(crate) scale: i32,
    pub(crate) printed: Printed,
}

impl<'t> Grid<'t> {
    pub(crate) fn read(table: &'t Table) -> Result<Self, InputError> {
        let width = table
            .rows
            .iter()
            .map(|row| row.cells.len())
            .max()
            .unwrap_or(0);
        let invalid_span = table.header.iter().flatten().any(|cell| {
            cell.span == Some(0)
                || cell
                    .first_column
                    .checked_add(cell.span.unwrap_or(1))
                    .is_none()
        });
        if invalid_span || !table.place.holds(table.rows.len(), width + 1) {
            return Err(InputError::Position);
        }
        let values = read_values(table, width);
        let non_additive = non_additive_rows(table, &values);
        let columns = classify_columns(table, &values, &non_additive);
        let mut rows: Vec<GridRow> = Vec::with_capacity(values.len());
        for (index, ((row, values), is_non_additive)) in
            table.rows.iter().zip(values).zip(non_additive).enumerate()
        {
            let label = Label::parse(&row.label);
            let mut path = parent_of(&table.rows, index)
                .and_then(|parent| rows.get(parent))
                .map(|parent| parent.path.clone())
                .unwrap_or_default();
            if !label.text.is_empty() {
                path.push(label.text.clone());
            }
            let occurrence = rows.iter().filter(|other| other.path == path).count();
            rows.push(GridRow {
                own_unit: unit_in_label(&label.text),
                period: Mentions::find(&label.text),
                label,
                values,
                path,
                occurrence,
                is_non_additive,
            });
        }
        Ok(Self {
            table,
            columns,
            rows,
        })
    }

    pub(crate) fn reading(&self, row: usize, column: usize) -> Option<Reading> {
        let printed = self.rows.get(row)?.value(column).number()?;
        let profile = self.columns.get(column)?;
        let scale = printed.own_scale.unwrap_or(profile.scale);
        let center = match printed.own_scale {
            Some(_) => printed.value,
            None => printed.value.scaled(profile.scale)?,
        };
        let step = scale.checked_sub(i32::try_from(printed.decimals).ok()?)?;
        Some(Reading {
            interval: Interval::of_printed(center, step)?,
            unit: cell_unit(printed.mark, &profile.unit),
            scale,
            printed,
        })
    }

    pub(crate) fn is_repeated(&self, row: usize) -> bool {
        let Some(path) = self.rows.get(row).map(|row| &row.path) else {
            return false;
        };
        self.rows.iter().filter(|other| other.path == *path).count() > 1
    }

    /// The row as the document prints it, for a quote.
    pub(crate) fn quote(&self, row: usize) -> String {
        let Some(row) = self.table.rows.get(row) else {
            return String::new();
        };
        let mut quote = row.label.trim().to_owned();
        for cell in &row.cells {
            quote.push_str(" | ");
            quote.push_str(cell.trim());
        }
        quote
    }

    pub(crate) fn name(&self) -> &str {
        let first_line = self.table.title.lines().next().unwrap_or_default().trim();
        if first_line.is_empty() {
            "untitled table"
        } else {
            first_line
        }
    }

    /// The notes that belong to `row`: those with its mark and those with no
    /// mark.
    pub(crate) fn notes_of(&self, row: usize) -> impl Iterator<Item = &'t Note> {
        let marks = self
            .rows
            .get(row)
            .map(|row| row.label.footnotes.clone())
            .unwrap_or_default();
        self.table
            .notes
            .iter()
            .filter(move |note| note.mark.as_ref().is_none_or(|mark| marks.contains(mark)))
    }
}

fn cell_unit(mark: Option<Mark>, column: &Unit) -> Unit {
    match mark {
        None => column.clone(),
        Some(Mark::Currency(currency)) => match column {
            Unit::Currency(known) if known.can_equal(currency) => column.clone(),
            _ => Unit::Currency(currency),
        },
        Some(Mark::Percent) => Unit::Percent,
        Some(Mark::PercentagePoints) => Unit::PercentagePoints,
        Some(Mark::BasisPoints) => Unit::BasisPoints,
        Some(Mark::Multiple) => Unit::Dimensionless,
    }
}

/// The nearest row above with a smaller indent.
pub(crate) fn parent_of(rows: &[Row], index: usize) -> Option<usize> {
    let indent = rows.get(index)?.indent;
    rows.iter()
        .take(index)
        .rposition(|row| row.indent < indent && !row.label.trim().is_empty())
}

fn read_values(table: &Table, width: usize) -> Vec<Vec<CellValue>> {
    let column_cells = |column: usize| {
        table
            .rows
            .iter()
            .filter_map(move |row| row.cells.get(column))
            .map(String::as_str)
    };
    let neutral_style = {
        let uses = |style: NumberStyle, other: NumberStyle| {
            (0..width).any(|column| detect_style(column_cells(column), other) == Some(style))
        };
        let comma_only = uses(NumberStyle::Comma, NumberStyle::Point)
            && !uses(NumberStyle::Point, NumberStyle::Comma);
        if comma_only {
            NumberStyle::Comma
        } else {
            NumberStyle::Point
        }
    };
    let styles: Vec<Option<NumberStyle>> = (0..width)
        .map(|column| detect_style(column_cells(column), neutral_style))
        .collect();
    table
        .rows
        .iter()
        .map(|row| {
            styles
                .iter()
                .enumerate()
                .map(|(column, style)| {
                    let text = row.cells.get(column).map_or("", String::as_str);
                    match style {
                        Some(style) => parse_cell(text, *style),
                        None => CellValue::Opaque,
                    }
                })
                .collect()
        })
        .collect()
}

impl Table {
    /// Makes a table from a grid of strings with labels in column 0.
    ///
    /// The leading spaces of a label are its indent. The spans of the header
    /// cells are unknown.
    #[must_use]
    pub fn from_grid(place: Place, title: &str, header_rows: usize, grid: &[Vec<String>]) -> Self {
        let (header, body) = grid.split_at(header_rows.min(grid.len()));
        let header = header
            .iter()
            .map(|cells| {
                cells
                    .iter()
                    .enumerate()
                    .filter(|(_, text)| !text.trim().is_empty())
                    .map(|(column, text)| HeaderCell {
                        text: text.trim().to_owned(),
                        first_column: column,
                        span: None,
                    })
                    .collect()
            })
            .collect();
        let rows = body
            .iter()
            .map(|cells| {
                let label = cells.first().map(String::as_str).unwrap_or_default();
                Row {
                    label: label.trim().to_owned(),
                    indent: label.len() - label.trim_start().len(),
                    rule_above: false,
                    cells: cells.iter().skip(1).cloned().collect(),
                }
            })
            .collect();
        Self {
            place,
            title: title.to_owned(),
            header,
            rows,
            notes: Vec::new(),
        }
    }
}

impl Note {
    pub(crate) fn words(&self) -> Vec<String> {
        words(&self.text)
    }
}
