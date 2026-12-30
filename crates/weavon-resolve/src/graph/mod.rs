//! The numbers of a document and the relations between them.
//!
//! A [`NumberGraph`] checks each [`Claim`] with exact arithmetic before it
//! records a relation. It calculates the tolerance, the periods and the
//! status itself, so a caller cannot record a proof that does not hold.

mod arithmetic;
mod check;
mod finding;
mod formula;
mod period;
mod quantity;
mod relation;

use std::fmt;

use crate::json::Writer;
use crate::names::{NonEmpty, QuantityId, RelationId, wire_enum};
use crate::selection::Revision;
use check::Checked;

pub use finding::{AbstentionReason, DiscrepancyCode, FindingKind, Flag, Severity, TruthFinding};
pub use period::{Period, PeriodBasis};
pub use quantity::{
    ColumnAdditivity, DisplayRounding, LabelPath, Quantity, RoundingMode, ScaleSource,
    SignConvention, SourceKind,
};
pub use relation::{
    Claim, Equation, Origin, OtherPeriods, Relation, RelationRefusalReason, RelationStatus,
    Tolerance, ToleranceBasis, ToleranceRule,
};

wire_enum! {
    /// The reader that found the tables.
    pub enum GridSource {
        /// A workbook.
        Xlsx => "xlsx",
        /// The layout mode of `pdftotext`.
        PdftotextLayout => "pdftotext_layout",
        /// The table reader of Weavon.
        WeavonSnap => "weavon_snap",
        /// An HTML document.
        Html => "html",
        /// A Word document.
        Docx => "docx",
        /// A Markdown document.
        Markdown => "markdown",
        /// More than one reader.
        Mixed => "mixed",
    }
}

/// The result that a solver gives to a relation that it does not want the
/// graph to prove.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Withheld {
    /// The solver did not finish its tests.
    Candidate,
    /// The solver refuses the relation.
    Refused(RelationRefusalReason),
}

/// The numbers of one or more documents.
#[derive(Debug, Clone, PartialEq)]
pub struct NumberGraph {
    grid_source: Option<GridSource>,
    revisions: NonEmpty<Revision>,
    quantities: Vec<Quantity>,
    index: Vec<(QuantityId, usize)>,
    relations: Vec<Relation>,
    relation_ids: Vec<RelationId>,
    outputs_by_input: Vec<(QuantityId, Vec<QuantityId>)>,
    findings: Vec<TruthFinding>,
}

impl NumberGraph {
    /// Returns a graph with no numbers.
    pub const fn new(grid_source: Option<GridSource>, revisions: NonEmpty<Revision>) -> Self {
        NumberGraph {
            grid_source,
            revisions,
            quantities: Vec::new(),
            index: Vec::new(),
            relations: Vec::new(),
            relation_ids: Vec::new(),
            outputs_by_input: Vec::new(),
            findings: Vec::new(),
        }
    }

    pub(super) fn has_relation(&self, id: &RelationId) -> bool {
        self.relation_ids.binary_search(id).is_ok()
    }

    /// Adds a number.
    ///
    /// # Errors
    ///
    /// The graph has a quantity with the same name, the quantity is in a
    /// revision that the graph does not have, or its value has more digits
    /// than the document prints.
    pub fn add_quantity(&mut self, quantity: Quantity) -> Result<(), GraphError> {
        let id = quantity.id.clone();
        let insert_at = match self.index.binary_search_by(|(known, _)| known.cmp(&id)) {
            Ok(_) => return Err(GraphError::DuplicateQuantity(id)),
            Err(at) => at,
        };
        let revision = quantity.selection.revision();
        if !self.revisions.iter().any(|known| known == revision) {
            return Err(GraphError::UnknownRevision(id));
        }
        if !quantity.agrees_with_display() {
            return Err(GraphError::ValueFinerThanDisplay(id));
        }
        self.index.insert(insert_at, (id, self.quantities.len()));
        self.quantities.push(quantity);
        Ok(())
    }

    /// Checks `claim` and records it with its result. A discrepancy that the
    /// document states becomes a finding with `flag`.
    ///
    /// # Errors
    ///
    /// The claim is not well formed, or its proof closes a cycle. The graph
    /// does not change.
    pub fn check(&mut self, claim: Claim, flag: Flag) -> Result<&Relation, GraphError> {
        let checked = check::check(self, claim, flag)?;
        self.record(checked)
    }

    /// Checks `claim` and records it only when it is proven.
    ///
    /// # Errors
    ///
    /// As [`NumberGraph::check`], and [`GraphError::NotProven`] when a check
    /// does not pass. The graph does not change.
    pub fn prove(&mut self, claim: Claim) -> Result<&Relation, GraphError> {
        let flag = Flag {
            severity: Severity::Error,
            code: DiscrepancyCode::TruthDiscrepancy,
        };
        let checked = check::check(self, claim, flag)?;
        if checked.relation.status != RelationStatus::Proven {
            return Err(GraphError::NotProven(
                checked.relation.claim.id,
                checked.relation.status,
            ));
        }
        self.record(checked)
    }

    /// Records `claim` with the result of the solver.
    ///
    /// # Errors
    ///
    /// The claim is not well formed. The graph does not change.
    pub fn withhold(&mut self, claim: Claim, result: Withheld) -> Result<&Relation, GraphError> {
        let checked = check::withhold(self, claim, result)?;
        self.record(checked)
    }

    fn record(&mut self, checked: Checked) -> Result<&Relation, GraphError> {
        let claim = &checked.relation.claim;
        if checked.relation.status == RelationStatus::Proven {
            self.refuse_cycle(claim)?;
            for input in claim.equation.inputs() {
                match self
                    .outputs_by_input
                    .binary_search_by(|(known, _)| known.cmp(input))
                {
                    Ok(at) => self.outputs_by_input[at].1.push(claim.output.clone()),
                    Err(at) => self
                        .outputs_by_input
                        .insert(at, (input.clone(), vec![claim.output.clone()])),
                }
            }
        }
        if let Err(at) = self.relation_ids.binary_search(&claim.id) {
            self.relation_ids.insert(at, claim.id.clone());
        }
        self.findings.extend(checked.finding);
        let index = self.relations.len();
        self.relations.push(checked.relation);
        Ok(&self.relations[index])
    }

    fn refuse_cycle(&self, claim: &Claim) -> Result<(), GraphError> {
        let inputs = claim.equation.inputs();
        let mut open = vec![&claim.output];
        let mut seen: Vec<&QuantityId> = Vec::new();
        while let Some(quantity) = open.pop() {
            if inputs.contains(&quantity) {
                return Err(GraphError::Cycle(claim.id.clone()));
            }
            if let Err(at) = seen.binary_search(&quantity) {
                seen.insert(at, quantity);
                if let Ok(idx) = self
                    .outputs_by_input
                    .binary_search_by(|(known, _)| known.cmp(quantity))
                {
                    open.extend(self.outputs_by_input[idx].1.iter());
                }
            }
        }
        Ok(())
    }

    /// Returns the quantity `id`.
    pub fn quantity(&self, id: &QuantityId) -> Option<&Quantity> {
        let pos = self
            .index
            .binary_search_by(|(known, _)| known.cmp(id))
            .ok()?;
        self.quantities.get(self.index[pos].1)
    }

    /// Returns the quantities in the order in which they were added.
    pub fn quantities(&self) -> &[Quantity] {
        &self.quantities
    }

    /// Returns the relations in the order in which they were recorded.
    pub fn relations(&self) -> &[Relation] {
        &self.relations
    }

    /// Returns the findings in the order in which they were made.
    pub fn findings(&self) -> &[TruthFinding] {
        &self.findings
    }

    /// Writes the graph as one `weavon.number_graph` object on one line, with
    /// a final newline. The same graph always gives the same bytes.
    pub fn to_json(&self) -> String {
        let mut w = Writer::new_object();
        w.str("schema", "weavon.number_graph");
        w.str("schema_version", "1.0");
        if let Some(grid_source) = self.grid_source {
            w.str("grid_source", grid_source.as_str());
        }
        w.begin_arr("revisions");
        for rev in self.revisions.iter() {
            w.arr_obj();
            rev.write_json(&mut w);
            w.end_obj();
        }
        w.end_arr();
        w.begin_arr("quantities");
        for quantity in &self.quantities {
            w.arr_obj();
            quantity.write_json(&mut w);
            w.end_obj();
        }
        w.end_arr();
        w.begin_arr("relations");
        for relation in &self.relations {
            w.arr_obj();
            relation.write_json(&mut w);
            w.end_obj();
        }
        w.end_arr();
        w.begin_arr("findings");
        for finding in &self.findings {
            w.arr_obj();
            finding.write_json(&mut w);
            w.end_obj();
        }
        w.end_arr();
        w.finish_line()
    }
}

/// A quantity or a claim that the graph cannot take.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum GraphError {
    /// The graph has a quantity with the same name.
    DuplicateQuantity(QuantityId),
    /// The quantity is in a revision that the graph does not have.
    UnknownRevision(QuantityId),
    /// The value has more digits than the document prints.
    ValueFinerThanDisplay(QuantityId),
    /// The graph has a relation with the same name.
    DuplicateRelation(RelationId),
    /// The claim uses a quantity that the graph does not have.
    UnknownQuantity(QuantityId),
    /// The output of the claim is also an input.
    OutputIsInput(QuantityId),
    /// The claim and the proven relations calculate a number from itself.
    Cycle(RelationId),
    /// The custom tolerance is negative, or is more than the rounding of the
    /// numbers can explain.
    InvalidTolerance(RelationId),
    /// The equation, origin and workbook expression do not agree.
    InvalidFormula(RelationId),
    /// The claim did not pass each check.
    NotProven(RelationId, RelationStatus),
}

impl fmt::Display for GraphError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            GraphError::DuplicateQuantity(id) => write!(f, "The graph has the quantity {id}"),
            GraphError::UnknownRevision(id) => {
                write!(
                    f,
                    "The quantity {id} is in a revision that the graph does not have"
                )
            }
            GraphError::ValueFinerThanDisplay(id) => {
                write!(
                    f,
                    "The value of {id} has more digits than the document prints"
                )
            }
            GraphError::DuplicateRelation(id) => write!(f, "The graph has the relation {id}"),
            GraphError::UnknownQuantity(id) => write!(f, "The graph has no quantity {id}"),
            GraphError::OutputIsInput(id) => {
                write!(f, "The quantity {id} is an input and the output")
            }
            GraphError::Cycle(id) => {
                write!(f, "The relation {id} calculates a number from itself")
            }
            GraphError::InvalidTolerance(id) => write!(
                f,
                "The tolerance of {id} is negative or is more than the rounding of its numbers"
            ),
            GraphError::InvalidFormula(id) => write!(
                f,
                "The formula of {id} needs a workbook origin and expression"
            ),
            GraphError::NotProven(id, status) => {
                write!(f, "The relation {id} is not proven")?;
                match status {
                    RelationStatus::Discrepancy { observed_residual } => {
                        write!(f, ". The stated number is off by {observed_residual}")
                    }
                    RelationStatus::Refused(reason) => write!(f, ". The cause is {reason}"),
                    RelationStatus::Candidate | RelationStatus::Proven => Ok(()),
                }
            }
        }
    }
}

impl std::error::Error for GraphError {}
