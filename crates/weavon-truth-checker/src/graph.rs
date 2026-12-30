//! The result of a check: numbers, relations and findings.

use crate::classify::{ColumnAdditivity, ScaleSource};
use crate::fixed::Fixed;
use crate::number::SignConvention;
use crate::period::Mentions;
use crate::table::Revision;
use crate::unit::Unit;
use crate::verify::Abstention;

/// A table cell. Column 0 holds the row labels, as in
/// [`crate::HeaderCell::first_column`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CellRef {
    /// The position in [`crate::Document::tables`].
    pub table: usize,
    /// The position in [`crate::Table::rows`].
    pub row: usize,
    /// The column of the table.
    pub column: usize,
}

/// How sure the checker is of a discrepancy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    /// The same sum holds in the other columns, or a sentence names the exact
    /// cell that it contradicts.
    Error,
    /// Only the label and the layout show the sum. No other column confirms it.
    Warning,
}

/// A stated number that the other numbers of the document contradict.
#[derive(Debug, Clone, PartialEq)]
pub struct Discrepancy {
    /// The stated value.
    pub stated: Fixed,
    /// The value that the other numbers give.
    pub expected: Fixed,
    /// `stated - expected`.
    pub residual: Fixed,
    /// The largest difference that rounding explains.
    pub tolerance: Fixed,
    /// How sure the checker is.
    pub severity: Severity,
    /// The cells that give the expected value.
    pub sources: Vec<CellRef>,
}

/// The result for one table number.
#[derive(Debug, Clone, PartialEq)]
pub enum Verdict {
    /// The number equals its sum within rounding.
    Holds,
    /// The number contradicts its sum.
    Discrepancy(Discrepancy),
    /// The checker does not judge the number.
    Abstained(Abstention),
}

/// The printed form of a number, for the rounding interval.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DisplayRounding {
    /// Printed digits after the decimal sign.
    pub shown_decimals: u32,
    /// The power of ten that the header or a scale word gives.
    pub header_scale: i32,
    /// Where the scale is printed.
    pub scale_source: ScaleSource,
}

/// Where the document prints a number.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Origin {
    /// A cell.
    Table {
        /// The cell.
        cell: CellRef,
        /// The caption of the table.
        table: String,
        /// The labels of the row, from the outermost to its own.
        row_path: Vec<String>,
        /// The headers of the column, from top to bottom.
        column_path: Vec<String>,
        /// Counts rows with the same labels, when there is more than one.
        occurrence: Option<usize>,
        /// Whether the table is a workbook sheet.
        is_sheet: bool,
    },
    /// A paragraph.
    Prose,
}

/// A number with its unit and its place.
#[derive(Debug, Clone, PartialEq)]
pub struct Quantity {
    /// A name that is unique in the graph.
    pub id: String,
    /// The locator, for example `report.pdf#p3/b2`.
    pub locator: String,
    /// The printed text.
    pub raw_text: String,
    /// The value in base units.
    pub value: Fixed,
    /// The unit.
    pub unit: Unit,
    /// Whether numbers like this one can be added.
    pub additivity: ColumnAdditivity,
    /// The printed form.
    pub rounding: DisplayRounding,
    /// How the sign is printed.
    pub sign: SignConvention,
    /// Where the document prints it.
    pub origin: Origin,
}

/// The arithmetic of a relation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RelationKind {
    /// The output is the sum of the inputs.
    Sum,
    /// The output is the first input minus the others.
    Difference,
    /// The output is the sum of the inputs with a sign for each.
    SignedSum,
    /// The output repeats the input.
    Identity,
}

/// The state of a relation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RelationStatus {
    /// It holds in every column that was checked.
    Proven,
    /// It holds here and fails in another column.
    Candidate,
    /// It fails here by `residual`.
    Discrepancy {
        /// `output - expected`.
        residual: Fixed,
    },
    /// The checker does not judge it.
    Refused(Abstention),
}

/// A link from input numbers to one output number.
#[derive(Debug, Clone, PartialEq)]
pub struct Relation {
    /// A name that is unique in the graph.
    pub id: String,
    /// The arithmetic.
    pub kind: RelationKind,
    /// The ids of the inputs, and whether each is subtracted.
    pub inputs: Vec<(String, bool)>,
    /// The id of the output.
    pub output: String,
    /// The largest difference that rounding explains.
    pub tolerance: Fixed,
    /// The number of columns that were checked.
    pub periods_tested: usize,
    /// The number of columns in which the relation holds.
    pub periods_held: usize,
    /// The chance that the relation holds by accident.
    pub chance_match_rate: f64,
    /// The state.
    pub status: RelationStatus,
}

/// Why a difference between two numbers is not reported as an error.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Silence {
    /// Rounding explains it.
    Rounding,
    /// One number is a percentage and the other a difference of percentages.
    PercentVsPoints,
    /// One number is a revision or an early estimate.
    RestatedPeriod,
    /// A hedge, a footnote or a repeated label makes the comparison unclear.
    AmbiguousQualifier,
}

/// What a finding says.
#[derive(Debug, Clone, PartialEq)]
pub enum FindingKind {
    /// The stated number is wrong, or one of its sources is.
    Discrepancy {
        /// The id of the stated number.
        stated: String,
        /// How sure the checker is.
        severity: Severity,
        /// The value that the sources give.
        expected: Fixed,
        /// `stated - expected`.
        delta: Fixed,
    },
    /// The numbers differ, and the checker knows a reason.
    Abstained(Silence),
}

/// A message for the reader of the document.
#[derive(Debug, Clone, PartialEq)]
pub struct Finding {
    /// A name that is unique in the graph.
    pub id: String,
    /// The relation that the finding is about.
    pub relation: String,
    /// What it says.
    pub kind: FindingKind,
    /// The text for a person.
    pub message: String,
    /// The locator of the stated number.
    pub locator: String,
    /// The printed row or sentence.
    pub quote: String,
}

/// All numbers of a document and what the checker says about them.
#[derive(Debug, Clone, PartialEq)]
pub struct NumberGraph {
    pub(crate) revision: Revision,
    pub(crate) quantities: Vec<Quantity>,
    pub(crate) relations: Vec<Relation>,
    pub(crate) findings: Vec<Finding>,
    pub(crate) verdicts: Vec<(CellRef, Verdict)>,
}

impl NumberGraph {
    /// The numbers, tables first.
    #[must_use]
    pub fn quantities(&self) -> &[Quantity] {
        &self.quantities
    }

    /// The relations between them.
    #[must_use]
    pub fn relations(&self) -> &[Relation] {
        &self.relations
    }

    /// The findings, errors and explained differences.
    #[must_use]
    pub fn findings(&self) -> &[Finding] {
        &self.findings
    }

    /// The findings that report a wrong number.
    pub fn discrepancies(&self) -> impl Iterator<Item = &Finding> {
        self.findings
            .iter()
            .filter(|finding| matches!(finding.kind, FindingKind::Discrepancy { .. }))
    }

    /// The result for a cell, or `None` when the cell holds no number.
    #[must_use]
    pub fn verdict(&self, cell: CellRef) -> Option<&Verdict> {
        let idx = self
            .verdicts
            .binary_search_by_key(&cell, |(k, _)| *k)
            .ok()?;
        Some(&self.verdicts[idx].1)
    }

    pub(crate) fn insert_verdict(&mut self, cell: CellRef, verdict: Verdict) {
        match self.verdicts.binary_search_by_key(&cell, |(k, _)| *k) {
            Ok(idx) => self.verdicts[idx].1 = verdict,
            Err(idx) => self.verdicts.insert(idx, (cell, verdict)),
        }
    }
}

/// The period of a column, from its headers.
pub(crate) fn period_of(origin: &Origin) -> (Option<String>, Mentions) {
    match origin {
        Origin::Prose => (None, Mentions::default()),
        Origin::Table { column_path, .. } => {
            let label = column_path.join(" ");
            let mentions = Mentions::find(&label);
            ((!label.is_empty()).then_some(label), mentions)
        }
    }
}
