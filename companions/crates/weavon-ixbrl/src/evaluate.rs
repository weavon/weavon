//! Checks each declared calculation in each context with exact intervals.

use std::collections::{HashMap, HashSet};
use std::fmt;

use crate::calc_linkbase::{Calculation, Calculations, ConceptRef, Defect};
use crate::decimal::{Decimal, MAX_EXPONENT};
use crate::error::{Error, ErrorKind};
use crate::ixbrl::{Accuracy, Cell, Fact, Filing, Number, Unreadable};
use crate::name::Name;

const MAX_STEPS: usize = 5_000_000;
const MAX_SHOWN_OBSTACLES: usize = 5;

/// The facts of a filing and the result of each declared calculation.
#[derive(Debug)]
pub struct NumberGraph<'a> {
    pub(crate) filing: &'a Filing,
    pub(crate) calculations: &'a Calculations,
    pub(crate) concepts: Concepts<'a>,
    relations: Vec<Relation<'a>>,
    unbound: Vec<Unbound<'a>>,
}

/// One declared calculation for one stated total.
#[derive(Debug, Clone)]
pub struct Relation<'a> {
    /// The calculation in the linkbase.
    pub calculation: &'a Calculation,
    /// The index of the total in [`Filing::facts`].
    pub output: usize,
    /// The parts that the filing states.
    ///
    /// A refused relation can have fewer inputs than the calculation has parts.
    /// When no part has a fact with the aspects of the total, the inputs are the
    /// nearest facts that the check did not accept.
    pub inputs: Vec<Input>,
    /// The largest difference that the declared rounding explains.
    pub rounding_bound: Decimal,
    /// The result.
    pub status: Status,
}

/// One part of a relation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Input {
    /// The index of the part in [`Filing::facts`].
    pub fact: usize,
    /// The number that multiplies the part.
    pub weight: Decimal,
}

/// The result of one calculation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    /// The total is inside the rounding interval of its parts.
    Proven {
        /// The total minus the sum of the parts.
        residual: Decimal,
    },
    /// The total is outside the rounding interval of its parts.
    Discrepancy {
        /// The sum of the parts.
        expected: Decimal,
        /// The total minus the sum of the parts.
        residual: Decimal,
    },
    /// The filing does not state all that the check needs. The list is never
    /// empty, and its first item is the main cause.
    Refused(Vec<Obstacle>),
}

/// A total that has no part in the filing, so no relation can name one.
#[derive(Debug, Clone)]
pub struct Unbound<'a> {
    /// The calculation in the linkbase.
    pub calculation: &'a Calculation,
    /// The index of the total in [`Filing::facts`].
    pub output: usize,
    /// The causes.
    pub obstacles: Vec<Obstacle>,
}

/// One reason why a calculation was not checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Obstacle {
    /// The concept with the problem.
    pub concept: String,
    /// The problem.
    pub cause: Cause,
}

/// The problem with a concept in a calculation. A cause that comes first in this
/// list is reported first.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Cause {
    /// The linkbase makes the total a part of itself.
    Circular,
    /// The linkbase names the part two times.
    RepeatedPart,
    /// The part has a fact only in a different unit.
    Unit,
    /// The part has a fact only with different dimensions.
    Dimensions,
    /// The part has a fact only for a different period.
    Period,
    /// The part has no fact, or only a nil fact.
    Missing,
    /// A fact has text that is not a number.
    Unreadable,
    /// Two facts state different values for the same aspects.
    Duplicates,
    /// A fact does not say how exact it is.
    Accuracy,
    /// A fact has more digits than it says are correct.
    ExcessDigits,
    /// The exact result does not fit in 38 digits.
    Overflow,
    /// The relation closes a cycle with calculations of other roles.
    CircularRoles,
}

/// A statement about a declared calculation of the filing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TruthFinding {
    /// The filing contradicts its own calculation.
    Discrepancy {
        /// The index of the relation in [`NumberGraph::relations`].
        relation: usize,
        /// The sum of the parts.
        expected: Decimal,
        /// The stated total minus the sum of the parts.
        delta: Decimal,
        /// The finding in one sentence.
        message: String,
    },
    /// The check saw a possible problem and made no claim.
    Abstained {
        /// The index of the relation in [`NumberGraph::relations`].
        relation: usize,
        /// The main cause. It is `None` when rounding explains the difference.
        cause: Option<Cause>,
        /// The finding in one sentence.
        message: String,
    },
}

/// The value of a concept in one cell, from all facts that state it.
#[derive(Clone, Copy)]
struct Operand {
    fact: usize,
    value: Decimal,
    /// The distance to the lowest exact value.
    below: Decimal,
    /// The distance to the highest exact value.
    above: Decimal,
}

/// Finds the facts of a concept from the `id` in the linkbase.
#[derive(Debug)]
pub(crate) struct Concepts<'a> {
    names: Vec<&'a Name>,
    by_name: HashMap<(&'a str, &'a str), usize>,
    by_id: HashMap<String, Option<usize>>,
    calculations: &'a Calculations,
}

impl<'a> Concepts<'a> {
    fn new(filing: &'a Filing, calculations: &'a Calculations) -> Self {
        let mut concepts = Concepts {
            names: Vec::new(),
            by_name: HashMap::new(),
            by_id: HashMap::new(),
            calculations,
        };
        let mut seen = HashSet::new();
        for Fact {
            concept,
            concept_id,
            ..
        } in &filing.facts
        {
            if !seen.insert((concept_id, concept.prefix())) {
                continue;
            }
            if *concept_id == concepts.names.len() {
                concepts.names.push(concept);
            }
            concepts
                .by_name
                .insert((concept.namespace(), concept.local()), *concept_id);
            concepts
                .by_id
                .entry(format!("{}_{}", concept.prefix(), concept.local()))
                .and_modify(|known| *known = known.filter(|known| known == concept_id))
                .or_insert(Some(*concept_id));
        }
        concepts
    }

    pub(crate) fn find(&self, concept: &ConceptRef) -> Option<usize> {
        match self.calculations.declared_name(concept) {
            Some(name) => self.by_name.get(&name).copied(),
            None => self.by_id.get(&concept.id).copied().flatten(),
        }
    }

    /// The name of the concept in the filing, or its `id` when it has no fact.
    pub(crate) fn label(&self, concept: &ConceptRef) -> String {
        match self.find(concept).and_then(|id| self.names.get(id)) {
            Some(name) => name.to_string(),
            None => concept.id.replacen('_', ":", 1),
        }
    }
}

/// Finds facts by concept and aspects.
#[derive(Default)]
struct Index {
    cells: HashMap<usize, Vec<Cell>>,
    facts: HashMap<(usize, Cell), Vec<usize>>,
    /// The first readable fact when one aspect is ignored.
    near: HashMap<(usize, Cell), usize>,
}

const ASPECTS: [Cause; 3] = [Cause::Unit, Cause::Dimensions, Cause::Period];

fn ignoring(aspect: Cause, cell: Cell) -> Cell {
    match aspect {
        Cause::Unit => Cell { unit: None, ..cell },
        Cause::Dimensions => Cell {
            dimensions: None,
            ..cell
        },
        _ => Cell {
            period: None,
            ..cell
        },
    }
}

impl Index {
    fn new(filing: &Filing) -> Self {
        let mut index = Index::default();
        for (position, fact) in filing.facts.iter().enumerate() {
            let cell = Cell {
                context: None,
                ..fact.cell
            };
            let facts = index.facts.entry((fact.concept_id, cell)).or_default();
            if facts.is_empty() {
                index.cells.entry(fact.concept_id).or_default().push(cell);
            }
            facts.push(position);
            if fact.reading.is_ok() {
                for aspect in ASPECTS {
                    let key = (fact.concept_id, ignoring(aspect, cell));
                    index.near.entry(key).or_insert(position);
                }
            }
        }
        index
    }

    fn at(&self, concept: Option<usize>, cell: Cell) -> &[usize] {
        concept
            .and_then(|concept| self.facts.get(&(concept, cell)))
            .map_or(&[], Vec::as_slice)
    }

    /// Finds a fact that differs from `cell` in one aspect only.
    fn nearest(&self, concept: Option<usize>, cell: Cell) -> Option<(Cause, usize)> {
        ASPECTS.into_iter().find_map(|aspect| {
            let fact = self.near.get(&(concept?, ignoring(aspect, cell)))?;
            Some((aspect, *fact))
        })
    }
}

impl<'a> NumberGraph<'a> {
    /// Checks each calculation for each total that the filing states.
    ///
    /// A calculation uses only facts with the same entity, period, dimensions
    /// and unit as the total. The function makes no claim when one part is
    /// missing or is not exact enough.
    ///
    /// # Errors
    ///
    /// The filing and the linkbase together need more than 5000000 steps.
    pub fn check(filing: &'a Filing, calculations: &'a Calculations) -> Result<Self, Error> {
        let checker = Checker {
            filing,
            index: Index::new(filing),
            concepts: Concepts::new(filing, calculations),
        };
        let mut relations = Vec::new();
        let mut unbound = Vec::new();
        let mut proven = ProvenEdges::default();
        for calculation in calculations {
            let Some(total) = checker.concepts.find(&calculation.total) else {
                continue;
            };
            for cell in checker.index.cells.get(&total).into_iter().flatten() {
                proven.steps += 1 + calculation.parts.len();
                match checker.check(calculation, total, *cell) {
                    None => {}
                    Some(Err(total)) => unbound.push(total),
                    Some(Ok(mut relation)) => {
                        if matches!(relation.status, Status::Proven { .. })
                            && !proven.accept(&relation)
                        {
                            relation.rounding_bound = Decimal::ZERO;
                            relation.status = Status::Refused(vec![Obstacle {
                                concept: checker.concepts.label(&calculation.total),
                                cause: Cause::CircularRoles,
                            }]);
                        }
                        relations.push(relation);
                    }
                }
                if proven.steps > MAX_STEPS {
                    return Err(Error {
                        document: filing.name().to_owned(),
                        line: None,
                        kind: ErrorKind::Limit("5000000 steps in its calculations"),
                    });
                }
            }
        }
        Ok(NumberGraph {
            filing,
            calculations,
            concepts: checker.concepts,
            relations,
            unbound,
        })
    }

    /// The result of each calculation, in the order of the linkbase.
    #[must_use]
    pub fn relations(&self) -> &[Relation<'a>] {
        &self.relations
    }

    /// The totals with no part in the filing.
    #[must_use]
    pub fn unbound(&self) -> &[Unbound<'a>] {
        &self.unbound
    }

    /// The facts that the graph describes.
    #[must_use]
    pub fn filing(&self) -> &'a Filing {
        self.filing
    }

    /// The findings, in the order of the relations.
    ///
    /// A relation that holds exactly has no finding.
    #[must_use]
    pub fn findings(&self) -> Vec<TruthFinding> {
        self.relations
            .iter()
            .enumerate()
            .filter_map(|(index, relation)| self.finding(index, relation))
            .collect()
    }

    fn finding(&self, index: usize, relation: &Relation<'_>) -> Option<TruthFinding> {
        let total = self.describe(relation.output);
        match &relation.status {
            Status::Proven { residual } if residual.is_zero() => None,
            Status::Proven { residual } => Some(TruthFinding::Abstained {
                relation: index,
                cause: None,
                message: format!(
                    "{total}. Rounding explains the difference of {} from the sum of its parts, because it can be up to {}.",
                    residual.abs(),
                    relation.rounding_bound,
                ),
            }),
            Status::Discrepancy { expected, residual } => Some(TruthFinding::Discrepancy {
                relation: index,
                expected: *expected,
                delta: *residual,
                message: format!(
                    "{total}. Its parts add up to {expected}. The difference is {}, and rounding explains at most {}.",
                    residual.abs(),
                    relation.rounding_bound,
                ),
            }),
            Status::Refused(obstacles) => {
                let shown: Vec<String> = obstacles
                    .iter()
                    .take(MAX_SHOWN_OBSTACLES)
                    .map(|item| format!("{} {}", item.concept, item.cause))
                    .collect();
                let hidden = obstacles.len() - shown.len();
                let more = if hidden > 0 {
                    format!(", and {hidden} more")
                } else {
                    String::new()
                };
                Some(TruthFinding::Abstained {
                    relation: index,
                    cause: obstacles.first().map(|item| item.cause),
                    message: format!("{total}. It was not checked: {}{more}.", shown.join(", ")),
                })
            }
        }
    }

    fn describe(&self, fact: usize) -> String {
        let fact = &self.filing.facts[fact];
        let mut text = fact.concept.to_string();
        if let Ok(number) = &fact.reading {
            text.push_str(&format!(" is {}", number.value));
        }
        if let Some(unit) = self.filing.unit(fact) {
            text.push_str(&format!(" {unit}"));
        }
        if let Some(context) = self.filing.context(fact) {
            text.push_str(&format!(" for {}", context.period));
            for label in context.dimensions.labels() {
                text.push_str(&format!(", {label}"));
            }
        }
        text
    }
}

struct Checker<'a> {
    filing: &'a Filing,
    index: Index,
    concepts: Concepts<'a>,
}

impl<'a> Checker<'a> {
    /// Checks one calculation in one cell. Gives `None` when the total is nil.
    fn check(
        &self,
        calculation: &'a Calculation,
        total: usize,
        cell: Cell,
    ) -> Option<Result<Relation<'a>, Unbound<'a>>> {
        let stated = self.index.at(Some(total), cell);
        let mut obstacles = Vec::new();
        let obstacle = |concept: &ConceptRef, cause| Obstacle {
            concept: self.concepts.label(concept),
            cause,
        };
        let total_id = total;
        let total = match self.operand(stated) {
            Err(Cause::Missing) => return None,
            Ok(total) => Some(total),
            Err(cause) => {
                obstacles.push(obstacle(&calculation.total, cause));
                None
            }
        };
        match calculation.defect {
            Some(Defect::Circular) => obstacles.push(obstacle(&calculation.total, Cause::Circular)),
            Some(Defect::RepeatedPart) => {
                obstacles.push(obstacle(&calculation.total, Cause::RepeatedPart))
            }
            None => {}
        }

        let mut part_ids = HashSet::new();
        let mut operands = Vec::new();
        let mut inputs = Vec::new();
        let mut near = Vec::new();
        for part in &calculation.parts {
            let weight = part.weight;
            let concept = self.concepts.find(&part.concept);
            if let Some(id) = concept {
                if id == total_id && calculation.defect != Some(Defect::Circular) {
                    obstacles.push(obstacle(&calculation.total, Cause::Circular));
                } else if !part_ids.insert(id) && calculation.defect != Some(Defect::RepeatedPart) {
                    obstacles.push(obstacle(&part.concept, Cause::RepeatedPart));
                }
            }
            let facts = self.index.at(concept, cell);
            match self.operand(facts) {
                Ok(operand) => {
                    inputs.push(Input {
                        fact: operand.fact,
                        weight,
                    });
                    operands.push((operand, weight));
                }
                Err(Cause::Missing) if facts.is_empty() => {
                    let nearest = self.index.nearest(concept, cell);
                    near.extend(nearest.map(|(_, fact)| Input { fact, weight }));
                    let cause = nearest.map_or(Cause::Missing, |(aspect, _)| aspect);
                    obstacles.push(obstacle(&part.concept, cause));
                }
                Err(cause) => {
                    inputs.extend(
                        self.first_readable(facts)
                            .map(|fact| Input { fact, weight }),
                    );
                    obstacles.push(obstacle(&part.concept, cause));
                }
            }
        }

        let output = total
            .map(|total| total.fact)
            .or_else(|| self.first_readable(stated));
        for list in [&mut inputs, &mut near] {
            list.retain(|input| Some(input.fact) != output);
        }
        if inputs.is_empty() {
            inputs = near;
        }
        let checked = match (total, obstacles.is_empty()) {
            (Some(total), true) => compare(total, &operands),
            _ => None,
        };
        if checked.is_none() && obstacles.is_empty() {
            obstacles.push(obstacle(&calculation.total, Cause::Overflow));
        }
        obstacles.sort_by_key(|item| item.cause);
        let Some(output) = output.filter(|_| !inputs.is_empty()) else {
            return Some(Err(Unbound {
                calculation,
                output: output.unwrap_or(stated[0]),
                obstacles,
            }));
        };
        let (status, rounding_bound) =
            checked.unwrap_or((Status::Refused(obstacles), Decimal::ZERO));
        Some(Ok(Relation {
            calculation,
            output,
            inputs,
            rounding_bound,
            status,
        }))
    }

    fn first_readable(&self, facts: &[usize]) -> Option<usize> {
        facts
            .iter()
            .copied()
            .find(|fact| self.filing.facts[*fact].reading.is_ok())
    }

    /// Joins all facts that state one value.
    ///
    /// The value is the most exact one. The interval is the intersection of the
    /// intervals of all facts, as Calculations 1.1 defines it in section 5.5.
    fn operand(&self, facts: &[usize]) -> Result<Operand, Cause> {
        let mut numbers: Vec<(usize, Number, Decimal)> = Vec::new();
        let mut has_nil = false;
        for fact in facts {
            match &self.filing.facts[*fact].reading {
                Ok(number) => numbers.push((*fact, *number, half_width(number)?)),
                Err(Unreadable::Nil) => has_nil = true,
                Err(_) => return Err(Cause::Unreadable),
            }
        }
        let is_less = |a: Decimal, b: Decimal| a.checked_sub(b).map(Decimal::is_negative);
        let mut best = *numbers.first().ok_or(Cause::Missing)?;
        if has_nil {
            return Err(Cause::Duplicates);
        }
        for number in &numbers {
            if is_less(number.2, best.2).ok_or(Cause::Overflow)? {
                best = *number;
            }
        }
        let (fact, Number { value, .. }, half) = best;
        let mut operand = Operand {
            fact,
            value,
            below: half,
            above: half,
        };
        for (_, number, half) in &numbers {
            let offset = value.checked_sub(number.value).ok_or(Cause::Overflow)?;
            let below = half.checked_add(offset).ok_or(Cause::Overflow)?;
            let above = half.checked_sub(offset).ok_or(Cause::Overflow)?;
            if below.is_negative() || above.is_negative() {
                return Err(Cause::Duplicates);
            }
            if is_less(below, operand.below).ok_or(Cause::Overflow)? {
                operand.below = below;
            }
            if is_less(above, operand.above).ok_or(Cause::Overflow)? {
                operand.above = above;
            }
        }
        Ok(operand)
    }
}

/// Half of the last correct digit of a number.
fn half_width(number: &Number) -> Result<Decimal, Cause> {
    match number.accuracy {
        Accuracy::Exact => Ok(Decimal::ZERO),
        Accuracy::Unknown => Err(Cause::Accuracy),
        Accuracy::Decimals(places) => {
            let last_digit = places
                .checked_neg()
                .filter(|digit| *digit <= MAX_EXPONENT)
                .ok_or(Cause::Accuracy)?;
            if !number.value.is_multiple_of_power(last_digit) {
                return Err(Cause::ExcessDigits);
            }
            last_digit
                .checked_sub(1)
                .and_then(|exponent| Decimal::new(5, exponent))
                .ok_or(Cause::Accuracy)
        }
    }
}

/// Compares the total with the weighted sum of its parts. The result has the
/// rounding bound on the side of the difference. Gives `None` on overflow.
fn compare(total: Operand, parts: &[(Operand, Decimal)]) -> Option<(Status, Decimal)> {
    let mut expected = Decimal::ZERO;
    let mut below = Decimal::ZERO;
    let mut above = Decimal::ZERO;
    for (part, weight) in parts {
        let (low, high) = if weight.is_negative() {
            (part.above, part.below)
        } else {
            (part.below, part.above)
        };
        expected = expected.checked_add(part.value.checked_mul(*weight)?)?;
        below = below.checked_add(low.checked_mul(weight.abs())?)?;
        above = above.checked_add(high.checked_mul(weight.abs())?)?;
    }
    let expected = expected.coarsened_to(total.value.exponent());
    let residual = total
        .value
        .checked_sub(expected)?
        .coarsened_to(total.value.exponent());
    let bound = if residual.is_negative() {
        total.above.checked_add(below)?
    } else {
        total.below.checked_add(above)?
    };
    let excess = residual.abs().checked_sub(bound)?;
    let status = if excess.is_zero() || excess.is_negative() {
        Status::Proven { residual }
    } else {
        Status::Discrepancy { expected, residual }
    };
    Some((status, bound))
}

/// The relations that hold, as edges from each part to its total.
///
/// Two roles can declare the same equation in two directions. Both hold, but a
/// number graph must not derive a number from itself.
#[derive(Default)]
struct ProvenEdges {
    totals: HashMap<usize, Vec<usize>>,
    steps: usize,
}

impl ProvenEdges {
    /// Adds a relation unless it closes a cycle.
    fn accept(&mut self, relation: &Relation<'_>) -> bool {
        let parts: HashSet<usize> = relation.inputs.iter().map(|input| input.fact).collect();
        let mut seen = HashSet::from([relation.output]);
        let mut open = vec![relation.output];
        while let Some(fact) = open.pop() {
            if parts.contains(&fact) {
                return false;
            }
            let totals = self.totals.get(&fact).map_or(&[][..], Vec::as_slice);
            self.steps += totals.len();
            if self.steps > MAX_STEPS {
                return false;
            }
            open.extend(totals.iter().filter(|total| seen.insert(**total)));
        }
        for part in parts {
            self.totals.entry(part).or_default().push(relation.output);
        }
        true
    }
}

impl fmt::Display for Cause {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Cause::Circular => "is a part of itself in the linkbase",
            Cause::RepeatedPart => "has one part two times in the linkbase",
            Cause::Unit => "has a fact only in a different unit",
            Cause::Dimensions => "has a fact only with different dimensions",
            Cause::Period => "has a fact only for a different period",
            Cause::Missing => "has no fact",
            Cause::Unreadable => "has a fact with no readable number",
            Cause::Duplicates => "has facts with different values",
            Cause::Accuracy => "has a fact that does not state its accuracy",
            Cause::ExcessDigits => "has a fact with more digits than its accuracy permits",
            Cause::Overflow => "needs more than 38 digits",
            Cause::CircularRoles => "is a part of its own parts in a different role",
        })
    }
}
