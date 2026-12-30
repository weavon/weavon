//! Builds the number graph of a document.

use crate::classify::{ColumnAdditivity, ScaleSource};
use crate::fixed::{Fixed, Interval};
use crate::graph::{
    CellRef, Discrepancy, DisplayRounding, Finding, FindingKind, NumberGraph, Origin, Quantity,
    Relation, RelationKind, RelationStatus, Severity, Silence, Verdict,
};
use crate::horizontal::{ColumnGroup, find_column_groups};
use crate::number::{Mark, SignConvention};
use crate::prose::{Claim, ClaimResult, check_passage};
use crate::table::{Document, Grid, InputError, Passage};
use crate::totals::{Group, MAX_CHANCE, Standing, find_groups};
use crate::verify::{Abstention, Outcome, SumCheck};

/// Checks the totals of each table and the numbers of each paragraph.
///
/// # Errors
///
/// Returns [`InputError::Position`] if a header span is invalid or the table exceeds the sheet.
pub fn check(document: &Document) -> Result<NumberGraph, InputError> {
    let grids: Vec<Grid<'_>> = document
        .tables
        .iter()
        .map(Grid::read)
        .collect::<Result<_, _>>()?;
    let mut builder = Builder {
        document,
        grids: &grids,
        graph: NumberGraph {
            revision: document.revision.clone(),
            quantities: Vec::new(),
            relations: Vec::new(),
            findings: Vec::new(),
            verdicts: Vec::new(),
        },
    };
    for (table, grid) in grids.iter().enumerate() {
        builder.add_cells(table, grid);
        for group in find_groups(grid) {
            builder.add_group(table, grid, &group);
        }
        for group in find_column_groups(grid) {
            builder.add_column_group(table, grid, &group);
        }
    }
    for (index, passage) in document.passages.iter().enumerate() {
        builder.add_passage(index, passage);
    }
    Ok(builder.graph)
}

struct Builder<'d, 'g> {
    document: &'d Document,
    grids: &'g [Grid<'d>],
    graph: NumberGraph,
}

fn quantity_id(cell: CellRef) -> String {
    format!("t{}.r{}.c{}", cell.table, cell.row, cell.column)
}

/// A cell from the position of its value, which does not count the labels.
fn cell_ref(table: usize, row: usize, value_column: usize) -> CellRef {
    CellRef {
        table,
        row,
        column: value_column + 1,
    }
}

impl Builder<'_, '_> {
    fn locator(&self, grid: &Grid<'_>, cell: CellRef) -> String {
        let source_id = &self.document.revision.source_id;
        grid.table
            .place
            .locator(source_id, Some((cell.row, cell.column)))
    }

    #[inline(never)]
    fn add_cells(&mut self, table: usize, grid: &Grid<'_>) {
        for (row, read) in grid.rows.iter().enumerate() {
            for (column, profile) in grid.columns.iter().enumerate() {
                let Some(reading) = grid.reading(row, column) else {
                    continue;
                };
                let cell = cell_ref(table, row, column);
                let raw_text = grid
                    .table
                    .rows
                    .get(row)
                    .and_then(|row| row.cells.get(column));
                let scale_source = match reading.printed.own_scale {
                    Some(_) => ScaleSource::Cell,
                    None => profile.scale_source,
                };
                let cell_additivity = cell_additivity(
                    profile.additivity,
                    reading.printed.mark,
                    read.is_non_additive,
                );
                self.graph.quantities.push(Quantity {
                    id: quantity_id(cell),
                    locator: self.locator(grid, cell),
                    raw_text: raw_text
                        .map(|text| text.trim().to_owned())
                        .unwrap_or_default(),
                    value: reading.interval.center,
                    unit: reading.unit,
                    additivity: cell_additivity,
                    rounding: DisplayRounding {
                        shown_decimals: reading.printed.decimals,
                        header_scale: reading.scale,
                        scale_source,
                    },
                    sign: reading.printed.sign,
                    origin: Origin::Table {
                        cell,
                        table: grid.name().to_owned(),
                        row_path: read.path.clone(),
                        column_path: profile.header.clone(),
                        occurrence: grid.is_repeated(row).then_some(read.occurrence),
                        is_sheet: grid.table.place.is_sheet(),
                    },
                });
                let reason = if cell_additivity == ColumnAdditivity::Additive {
                    Abstention::AmbiguousGrouping
                } else {
                    Abstention::NonAdditiveColumn
                };
                self.graph.insert_verdict(cell, Verdict::Abstained(reason));
            }
        }
    }

    #[inline(never)]
    fn add_group(&mut self, table: usize, grid: &Grid<'_>, group: &Group) {
        let (tested, held) = group.tested_and_held();
        for (column, outcome) in group.outcomes.iter().enumerate() {
            let sources: Vec<(CellRef, bool)> = group
                .terms
                .iter()
                .filter(|term| grid.reading(term.row, column).is_some())
                .map(|term| (cell_ref(table, term.row, column), term.is_negated))
                .collect();
            if *outcome == Outcome::Absent || sources.is_empty() {
                continue;
            }
            let cell = cell_ref(table, group.target, column);
            let status = status_of(group, outcome, tested == held);
            let tolerance = match outcome {
                Outcome::Checked(check) => check.tolerance,
                _ => rounding_reach(grid, group, column).unwrap_or(Fixed::ZERO),
            };
            let (kind, inputs) = arithmetic(&sources);
            if group.standing == Standing::Confirmed {
                self.mark_contra(&sources);
            }
            let relation = Relation {
                id: format!("sum.{}", self.graph.relations.len()),
                kind,
                inputs,
                output: quantity_id(cell),
                tolerance,
                periods_tested: tested.max(1),
                periods_held: held,
                chance_match_rate: group.chance,
                status,
            };
            if let Outcome::Checked(check) = outcome {
                self.add_sum_finding(grid, group, cell, &relation, check, &sources);
            }
            self.set_verdict(cell, verdict_of(status, outcome, group, &sources));
            self.graph.relations.push(relation);
        }
    }

    #[inline(never)]
    fn add_column_group(&mut self, table: usize, grid: &Grid<'_>, group: &ColumnGroup) {
        let (tested, held) = group.tested_and_held();
        for (row, outcome) in group.outcomes.iter().enumerate() {
            let sources: Vec<(CellRef, bool)> = group
                .terms
                .iter()
                .filter(|col| grid.reading(row, **col).is_some())
                .map(|col| (cell_ref(table, row, *col), false))
                .collect();
            if *outcome == Outcome::Absent || sources.is_empty() {
                continue;
            }
            let cell = cell_ref(table, row, group.target);
            let output_id = quantity_id(cell);
            let input_ids: Vec<String> = sources.iter().map(|(c, _)| quantity_id(*c)).collect();
            if self.would_make_cycle(&output_id, &input_ids) {
                continue;
            }
            let status = status_of_confirmed(outcome, tested == held);
            let tolerance = match outcome {
                Outcome::Checked(check) => check.tolerance,
                _ => row_rounding_reach(grid, group, row).unwrap_or(Fixed::ZERO),
            };
            let (kind, inputs) = arithmetic(&sources);
            let relation = Relation {
                id: format!("sum.{}", self.graph.relations.len()),
                kind,
                inputs,
                output: output_id,
                tolerance,
                periods_tested: tested.max(1),
                periods_held: held,
                chance_match_rate: group.chance,
                status,
            };
            if let Outcome::Checked(check) = outcome {
                self.add_sum_finding_with_standing(
                    grid,
                    Standing::Confirmed,
                    cell,
                    &relation,
                    check,
                    &sources,
                );
            }
            self.set_verdict(
                cell,
                verdict_of_standing(status, outcome, Standing::Confirmed, &sources),
            );
            self.graph.relations.push(relation);
        }
    }

    /// Whether adding edges `inputs -> output` creates a cycle with existing
    /// non-refused relations.
    fn would_make_cycle(&self, output: &str, inputs: &[String]) -> bool {
        let mut reached = vec![output];
        let mut next = 0;
        while let Some(node) = reached.get(next).copied() {
            next += 1;
            for relation in &self.graph.relations {
                if matches!(relation.status, RelationStatus::Refused(_)) {
                    continue;
                }
                if relation.inputs.iter().any(|(id, _)| id == node)
                    && !reached.contains(&relation.output.as_str())
                {
                    reached.push(relation.output.as_str());
                }
            }
        }
        inputs.iter().any(|id| reached.contains(&id.as_str()))
    }

    fn mark_contra(&mut self, sources: &[(CellRef, bool)]) {
        for (cell, _) in sources.iter().filter(|(_, is_negated)| *is_negated) {
            let id = quantity_id(*cell);
            let found = self
                .graph
                .quantities
                .iter_mut()
                .find(|quantity| quantity.id == id);
            if let Some(quantity) =
                found.filter(|quantity| quantity.sign == SignConvention::ExplicitSign)
            {
                quantity.sign = SignConvention::UnsignedContra;
            }
        }
    }

    /// Keeps the strongest result of a cell that several sums give, and the
    /// first of two equally strong ones.
    fn set_verdict(&mut self, cell: CellRef, verdict: Verdict) {
        let strength = |verdict: &Verdict| match verdict {
            Verdict::Discrepancy(_) => 2,
            Verdict::Holds => 1,
            Verdict::Abstained(_) => 0,
        };
        let current = self.graph.verdict(cell).map_or(0, strength);
        if current == 0 || strength(&verdict) > current {
            self.graph.insert_verdict(cell, verdict);
        }
    }

    fn add_sum_finding(
        &mut self,
        grid: &Grid<'_>,
        group: &Group,
        cell: CellRef,
        relation: &Relation,
        check: &SumCheck,
        sources: &[(CellRef, bool)],
    ) {
        self.add_sum_finding_with_standing(grid, group.standing, cell, relation, check, sources);
    }

    #[inline(never)]
    fn add_sum_finding_with_standing(
        &mut self,
        grid: &Grid<'_>,
        standing: Standing,
        cell: CellRef,
        relation: &Relation,
        check: &SumCheck,
        sources: &[(CellRef, bool)],
    ) {
        let kind = match relation.status {
            RelationStatus::Discrepancy { residual } => FindingKind::Discrepancy {
                stated: relation.output.clone(),
                severity: severity_of(standing),
                expected: check.expected,
                delta: residual,
            },
            RelationStatus::Proven | RelationStatus::Candidate if !check.residual.is_zero() => {
                FindingKind::Abstained(Silence::Rounding)
            }
            _ => return,
        };
        if matches!(kind, FindingKind::Discrepancy { .. }) && self.is_reported(&relation.output) {
            return;
        }
        let scale = grid
            .reading(cell.row, cell.column - 1)
            .map_or(0, |reading| reading.scale);
        let label = grid
            .rows
            .get(cell.row)
            .map_or("The total", |row| row.label.text.as_str());
        let header = grid
            .columns
            .get(cell.column - 1)
            .map(|profile| profile.header.join(" "))
            .filter(|header| !header.is_empty())
            .map(|header| format!(" ({header})"))
            .unwrap_or_default();
        let show = |value: Fixed| show(value, scale);
        let mut message = format!(
            "{label}{header} is {}. Its {} parts add up to {}. The difference is {}, and rounding explains at most {}.",
            show(check.stated),
            sources.len(),
            show(check.expected),
            show(check.residual),
            show(check.tolerance),
        );
        if matches!(kind, FindingKind::Discrepancy { .. }) && standing == Standing::LayoutOnly {
            message.push_str(" No other column confirms which rows belong to this total.");
        }
        self.push_finding(
            relation,
            kind,
            message,
            self.locator(grid, cell),
            grid.quote(cell.row),
        );
    }

    /// Whether another sum already shows that this number is wrong.
    fn is_reported(&self, output: &str) -> bool {
        self.graph.findings.iter().any(|finding| {
            matches!(&finding.kind, FindingKind::Discrepancy { stated, .. } if stated == output)
        })
    }

    fn push_finding(
        &mut self,
        relation: &Relation,
        kind: FindingKind,
        message: String,
        locator: String,
        quote: String,
    ) {
        self.graph.findings.push(Finding {
            id: format!("finding.{}", self.graph.findings.len()),
            relation: relation.id.clone(),
            kind,
            message,
            locator,
            quote,
        });
    }

    #[inline(never)]
    fn add_passage(&mut self, index: usize, passage: &Passage) {
        for (number, claim) in check_passage(&passage.text, self.grids)
            .into_iter()
            .enumerate()
        {
            self.add_claim(&format!("p{index}.n{number}"), passage, &claim);
        }
    }

    #[inline(never)]
    fn add_claim(&mut self, id: &str, passage: &Passage, claim: &Claim) {
        let (table, row, column) = claim.cell;
        let Some(grid) = self.grids.get(table) else {
            return;
        };
        let cell = cell_ref(table, row, column);
        let locator = passage
            .place
            .locator(&self.document.revision.source_id, None);
        self.graph.quantities.push(Quantity {
            id: id.to_owned(),
            locator: locator.clone(),
            raw_text: claim.raw_text.clone(),
            value: claim.check.stated,
            unit: claim.unit.clone(),
            additivity: grid
                .columns
                .get(column)
                .map_or(ColumnAdditivity::Unknown, |profile| profile.additivity),
            rounding: DisplayRounding {
                shown_decimals: claim.printed.decimals,
                header_scale: claim.printed.own_scale.unwrap_or(0),
                scale_source: ScaleSource::Cell,
            },
            sign: claim.printed.sign,
            origin: Origin::Prose,
        });
        let check = &claim.check;
        let is_unlikely = check.chance <= MAX_CHANCE;
        let (status, finding) = match claim.result {
            ClaimResult::Matches => (
                if is_unlikely {
                    RelationStatus::Proven
                } else {
                    RelationStatus::Refused(Abstention::ChanceMatch)
                },
                (!check.residual.is_zero()).then_some(FindingKind::Abstained(Silence::Rounding)),
            ),
            ClaimResult::Contradicts => (
                RelationStatus::Discrepancy {
                    residual: check.residual,
                },
                Some(FindingKind::Discrepancy {
                    stated: id.to_owned(),
                    severity: Severity::Error,
                    expected: check.expected,
                    delta: check.residual,
                }),
            ),
            ClaimResult::Silent(silence) => (
                RelationStatus::Refused(match silence {
                    Silence::PercentVsPoints => Abstention::IncompatibleUnits,
                    _ => Abstention::AmbiguousGrouping,
                }),
                Some(FindingKind::Abstained(silence)),
            ),
        };
        let relation = Relation {
            id: format!("repeat.{}", self.graph.relations.len()),
            kind: RelationKind::Identity,
            inputs: vec![(quantity_id(cell), false)],
            output: id.to_owned(),
            tolerance: check.tolerance,
            periods_tested: 1,
            periods_held: usize::from(check.holds),
            chance_match_rate: check.chance,
            status,
        };
        if let Some(kind) = finding {
            let printed = grid
                .table
                .rows
                .get(row)
                .and_then(|row| row.cells.get(column));
            let label = grid.rows.get(row).map_or("", |row| row.label.text.as_str());
            let message = format!(
                "The sentence gives {}. The table \"{}\" gives {} for {label}.",
                claim.raw_text,
                grid.name(),
                printed.map_or("", |text| text.trim()),
            );
            self.push_finding(&relation, kind, message, locator, claim.sentence.clone());
        }
        self.graph.relations.push(relation);
    }
}

fn cell_additivity(
    column: ColumnAdditivity,
    mark: Option<Mark>,
    is_non_additive_row: bool,
) -> ColumnAdditivity {
    match mark {
        Some(Mark::Percent) => {
            if is_non_additive_row || column == ColumnAdditivity::PercentChange {
                ColumnAdditivity::PercentChange
            } else {
                ColumnAdditivity::Ratio
            }
        }
        Some(Mark::PercentagePoints | Mark::BasisPoints) => ColumnAdditivity::NonAdditive,
        Some(Mark::Multiple) => ColumnAdditivity::Ratio,
        _ if is_non_additive_row && column == ColumnAdditivity::Additive => {
            ColumnAdditivity::NonAdditive
        }
        _ => column,
    }
}

fn severity_of(standing: Standing) -> Severity {
    match standing {
        Standing::Confirmed => Severity::Error,
        Standing::LayoutOnly | Standing::Unsettled => Severity::Warning,
    }
}

fn status_of_confirmed(outcome: &Outcome, holds_everywhere: bool) -> RelationStatus {
    let check = match outcome {
        Outcome::Checked(check) => check,
        Outcome::Refused(reason) => return RelationStatus::Refused(*reason),
        Outcome::Absent => return RelationStatus::Refused(Abstention::AmbiguousGrouping),
    };
    if !check.holds {
        RelationStatus::Discrepancy {
            residual: check.residual,
        }
    } else if holds_everywhere {
        RelationStatus::Proven
    } else {
        RelationStatus::Candidate
    }
}

fn status_of(group: &Group, outcome: &Outcome, holds_everywhere: bool) -> RelationStatus {
    let check = match outcome {
        Outcome::Checked(check) => check,
        Outcome::Refused(reason) => return RelationStatus::Refused(*reason),
        Outcome::Absent => return RelationStatus::Refused(Abstention::AmbiguousGrouping),
    };
    match (group.standing, check.holds) {
        (Standing::Unsettled, _) => RelationStatus::Refused(Abstention::AmbiguousGrouping),
        (_, false) => RelationStatus::Discrepancy {
            residual: check.residual,
        },
        (Standing::Confirmed, true) if holds_everywhere => RelationStatus::Proven,
        (Standing::Confirmed, true) => RelationStatus::Candidate,
        (Standing::LayoutOnly, true) => RelationStatus::Refused(Abstention::ChanceMatch),
    }
}

fn verdict_of(
    status: RelationStatus,
    outcome: &Outcome,
    group: &Group,
    sources: &[(CellRef, bool)],
) -> Verdict {
    verdict_of_standing(status, outcome, group.standing, sources)
}

fn verdict_of_standing(
    status: RelationStatus,
    outcome: &Outcome,
    standing: Standing,
    sources: &[(CellRef, bool)],
) -> Verdict {
    match (status, outcome) {
        (RelationStatus::Discrepancy { residual }, Outcome::Checked(check)) => {
            Verdict::Discrepancy(Discrepancy {
                stated: check.stated,
                expected: check.expected,
                residual,
                tolerance: check.tolerance,
                severity: severity_of(standing),
                sources: sources.iter().map(|(cell, _)| *cell).collect(),
            })
        }
        (RelationStatus::Refused(reason), _) => Verdict::Abstained(reason),
        _ => Verdict::Holds,
    }
}

fn row_rounding_reach(grid: &Grid<'_>, group: &ColumnGroup, row: usize) -> Option<Fixed> {
    std::iter::once(group.target)
        .chain(group.terms.iter().copied())
        .filter_map(|col| grid.reading(row, col))
        .try_fold(Interval::ZERO, |sum, reading| {
            sum.checked_add(reading.interval)
        })
        .map(|sum| sum.radius)
}

/// The sum of the half steps of all numbers in a sum.
fn rounding_reach(grid: &Grid<'_>, group: &Group, column: usize) -> Option<Fixed> {
    std::iter::once(group.target)
        .chain(group.terms.iter().map(|term| term.row))
        .filter_map(|row| grid.reading(row, column))
        .try_fold(Interval::ZERO, |sum, reading| {
            sum.checked_add(reading.interval)
        })
        .map(|sum| sum.radius)
}

/// The kind of a sum, with the inputs in the order that the kind needs.
fn arithmetic(sources: &[(CellRef, bool)]) -> (RelationKind, Vec<(String, bool)>) {
    let mut ordered = sources.to_vec();
    weavon_base::sort::sort_by_key(&mut ordered, |(_, is_negated)| *is_negated);
    let negated = ordered.iter().filter(|(_, is_negated)| *is_negated).count();
    let kind = match (ordered.len() - negated, negated) {
        (_, 0) => RelationKind::Sum,
        (1, _) => RelationKind::Difference,
        _ => RelationKind::SignedSum,
    };
    let inputs = ordered
        .into_iter()
        .map(|(cell, is_negated)| (quantity_id(cell), is_negated))
        .collect();
    (kind, inputs)
}

/// Writes a value in the scale of its column, as in `2,215,704`.
#[inline(never)]
fn show(value: Fixed, scale: i32) -> String {
    let exponent = value.exponent() - scale;
    let mut digits = value.units().unsigned_abs().to_string();
    let decimals = usize::try_from(-exponent).unwrap_or(0);
    digits.push_str(&"0".repeat(usize::try_from(exponent).unwrap_or(0)));
    if digits.len() <= decimals {
        digits.insert_str(0, &"0".repeat(decimals + 1 - digits.len()));
    }
    let (whole, fraction) = digits.split_at(digits.len() - decimals);
    let mut text = String::new();
    for (index, digit) in whole.chars().enumerate() {
        if index > 0 && (whole.len() - index) % 3 == 0 {
            text.push(',');
        }
        text.push(digit);
    }
    let fraction = fraction.trim_end_matches('0');
    if !fraction.is_empty() {
        text.push('.');
        text.push_str(fraction);
    }
    if value.units() < 0 {
        text.insert(0, '-');
    }
    text
}
