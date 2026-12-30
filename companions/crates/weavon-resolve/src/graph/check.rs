use super::arithmetic::{Measured, evaluate};
use super::finding::{AbstentionReason, FindingKind, Flag, TruthFinding};
use super::period::PeriodBasis;
use super::quantity::{ColumnAdditivity, Quantity, SignConvention, ends_in_total};
use super::relation::{
    Claim, Equation, Origin, Relation, RelationRefusalReason, RelationStatus, Tolerance,
    ToleranceBasis, ToleranceRule,
};
use super::{GraphError, NumberGraph, Withheld};
use crate::decimal::Decimal;
use crate::names::{FindingId, FormulaText, NonEmpty, NonEmptyText, QuoteExcerpt, RuleId};
use crate::rational::Rational;
use crate::selection::Evidence;
use crate::unit::Unit;

const MAX_CHANCE: f64 = 0.01;
const DISCREPANCY: RuleId = RuleId::known("truth.exact_arithmetic");

pub(super) struct Checked {
    pub(super) relation: Relation,
    pub(super) finding: Option<TruthFinding>,
}

struct Operands<'g> {
    inputs: Vec<&'g Quantity>,
    output: &'g Quantity,
}

impl<'g> Operands<'g> {
    fn all(&self) -> impl Iterator<Item = &'g Quantity> {
        self.inputs.iter().copied().chain([self.output])
    }
}

struct Sides {
    expected: Rational,
    residual: Rational,
    max_rounding_error: Rational,
}

enum Verdict {
    Status(RelationStatus),
    Abstained(RelationStatus, AbstentionReason),
    Discrepancy { expected: Decimal, delta: Decimal },
}

const fn refused(reason: RelationRefusalReason) -> Verdict {
    Verdict::Status(RelationStatus::Refused(reason))
}

struct Measurement<'g> {
    operands: Operands<'g>,
    sides: Result<Sides, RelationRefusalReason>,
    formula: Option<FormulaText>,
    tolerance: Tolerance,
    holds: bool,
}

impl Measurement<'_> {
    fn into_relation(self, claim: Claim, status: RelationStatus) -> Relation {
        Relation {
            claim,
            tolerance: self.tolerance,
            formula: self.formula,
            holds: self.holds,
            status,
        }
    }
}

pub(super) fn check(graph: &NumberGraph, claim: Claim, flag: Flag) -> Result<Checked, GraphError> {
    let measurement = measure(graph, &claim)?;
    let operands = &measurement.operands;
    let (status, finding) = match judge(graph, &claim, &measurement) {
        Verdict::Status(status) => (status, None),
        Verdict::Abstained(status, reason) => (status, Some(abstention(&claim, operands, reason))),
        Verdict::Discrepancy { expected, delta } => (
            RelationStatus::Discrepancy {
                observed_residual: delta,
            },
            Some(discrepancy(&claim, operands, flag, expected, delta)),
        ),
    };
    Ok(Checked {
        relation: measurement.into_relation(claim, status),
        finding,
    })
}

pub(super) fn withhold(
    graph: &NumberGraph,
    claim: Claim,
    result: Withheld,
) -> Result<Checked, GraphError> {
    let measurement = measure(graph, &claim)?;
    let status = match (&measurement.sides, result) {
        (Err(reason), _) if measurement.formula.is_some() => RelationStatus::Refused(*reason),
        (_, Withheld::Candidate) => RelationStatus::Candidate,
        (_, Withheld::Refused(reason)) => RelationStatus::Refused(reason),
    };
    Ok(Checked {
        relation: measurement.into_relation(claim, status),
        finding: None,
    })
}

fn measure<'g>(graph: &'g NumberGraph, claim: &Claim) -> Result<Measurement<'g>, GraphError> {
    let operands = operands(graph, claim)?;
    let formula = match (&claim.equation, claim.origin) {
        (Equation::XlsxFormula { expression, .. }, Origin::XlsxFormula) => Some(expression.clone()),
        (Equation::XlsxFormula { .. }, _) => {
            return Err(GraphError::InvalidFormula(claim.id.clone()));
        }
        (_, Origin::XlsxFormula) => Some(
            operands
                .output
                .formula_raw
                .clone()
                .ok_or_else(|| GraphError::InvalidFormula(claim.id.clone()))?,
        ),
        _ => None,
    };
    let sides = sides(&claim.equation, &operands, formula.as_ref());
    let (tolerance, holds) = tolerate(claim, &operands, sides.as_ref().ok())?;
    Ok(Measurement {
        operands,
        formula,
        sides,
        tolerance,
        holds,
    })
}

fn operands<'g>(graph: &'g NumberGraph, claim: &Claim) -> Result<Operands<'g>, GraphError> {
    if graph.relation_ids.contains(&claim.id) {
        return Err(GraphError::DuplicateRelation(claim.id.clone()));
    }
    let find = |id| {
        graph
            .quantity(id)
            .ok_or_else(|| GraphError::UnknownQuantity(id.clone()))
    };
    let inputs = claim.equation.inputs();
    if inputs.contains(&&claim.output) {
        return Err(GraphError::OutputIsInput(claim.output.clone()));
    }
    Ok(Operands {
        inputs: inputs.into_iter().map(find).collect::<Result<_, _>>()?,
        output: find(&claim.output)?,
    })
}

fn sides(
    equation: &Equation,
    operands: &Operands,
    formula: Option<&FormulaText>,
) -> Result<Sides, RelationRefusalReason> {
    use RelationRefusalReason::{IncompatibleUnits, InsufficientPrecision, UnevaluatedFormula};
    let value = formula
        .map(|expr| super::formula::evaluate(expr, &operands.inputs, operands.output))
        .transpose()?;
    if !units_agree(equation, operands) {
        return Err(IncompatibleUnits);
    }
    if let (Equation::XlsxFormula { .. }, Some(expected)) = (equation, value) {
        let residual = operands
            .output
            .value
            .rational()
            .and_then(|out| out.sub(expected))
            .ok_or(InsufficientPrecision)?;
        return Ok(Sides {
            expected,
            residual,
            max_rounding_error: Rational::ZERO,
        });
    }
    let sides = sides_in_one_unit(equation, operands).ok_or(InsufficientPrecision)?;
    if value.is_some_and(|formula| formula != sides.expected) {
        return Err(UnevaluatedFormula);
    }
    Ok(sides)
}

fn sides_in_one_unit(equation: &Equation, operands: &Operands) -> Option<Sides> {
    let inputs: Vec<Measured> = operands
        .inputs
        .iter()
        .map(|input| input.measured())
        .collect::<Option<_>>()?;
    compare(
        equation,
        &inputs,
        operands.output.measured()?,
        &operands.output.unit,
    )
}

fn compare(
    equation: &Equation,
    inputs: &[Measured],
    output: Measured,
    unit: &Unit,
) -> Option<Sides> {
    let scale = match unit {
        Unit::Percent | Unit::PercentagePoints => 100,
        Unit::BasisPoints => 10_000,
        _ => 1,
    };
    let result = evaluate(equation, inputs, scale)?;
    Some(Sides {
        expected: result.value,
        residual: output.value.sub(result.value)?,
        max_rounding_error: result.max_error.add(output.max_error)?,
    })
}

fn units_agree(equation: &Equation, operands: &Operands) -> bool {
    let Operands { inputs, output } = operands;
    if equation.is_quotient() {
        return inputs.windows(2).all(|pair| pair[0].unit == pair[1].unit)
            && matches!(
                output.unit,
                Unit::Dimensionless | Unit::Percent | Unit::PercentagePoints | Unit::BasisPoints
            );
    }
    if equation.coefficients().is_none() {
        return true;
    }
    let scale = |quantity: &Quantity| quantity.display_rounding.header_scale_pow10();
    inputs.iter().all(|input| {
        input.unit == output.unit
            && (!equation.is_unweighted_sum() || scale(input) == scale(output))
    })
}

fn tolerate(
    claim: &Claim,
    operands: &Operands,
    sides: Option<&Sides>,
) -> Result<(Tolerance, bool), GraphError> {
    let Some(sides) = sides else {
        return Ok((Tolerance::EXACT, false));
    };
    let invalid = || GraphError::InvalidTolerance(claim.id.clone());
    let tolerance = match claim.tolerance {
        ToleranceRule::Exact => Tolerance::EXACT,
        ToleranceRule::DisplayRounding => {
            let is_truncated = |quantity: &Quantity| quantity.display_rounding.is_truncated();
            let basis = match &claim.equation {
                Equation::XlsxFormula { .. } => ToleranceBasis::Exact,
                _ if operands.all().any(is_truncated) => ToleranceBasis::CustomBound,
                equation if equation.is_quotient() => ToleranceBasis::RatioInterval,
                _ => ToleranceBasis::SumOfHalfUlps,
            };
            let mut bound = sides.max_rounding_error;
            if matches!(claim.equation, Equation::Product(_))
                && basis == ToleranceBasis::SumOfHalfUlps
            {
                let cap = operands
                    .all()
                    .try_fold(Rational::ZERO, |sum, q| sum.add(q.measured()?.max_error))
                    .ok_or_else(invalid)?;
                bound = bound.min(cap);
            }
            match bound.decimal_bound() {
                Some(max_abs_error) => Tolerance {
                    max_abs_error,
                    basis,
                },
                None => Tolerance::EXACT,
            }
        }
        ToleranceRule::Custom(max_abs_error) => {
            let limit = max_abs_error.rational().ok_or_else(invalid)?;
            if limit < Rational::ZERO || limit > sides.max_rounding_error {
                return Err(invalid());
            }
            Tolerance {
                max_abs_error,
                basis: ToleranceBasis::CustomBound,
            }
        }
    };
    let limit = tolerance.max_abs_error.rational().ok_or_else(invalid)?;
    let holds = sides
        .residual
        .abs()
        .is_some_and(|residual| residual <= limit);
    Ok((tolerance, holds))
}

fn judge(graph: &NumberGraph, claim: &Claim, measurement: &Measurement) -> Verdict {
    let operands = &measurement.operands;
    if let Err(reason @ RelationRefusalReason::IncompatibleUnits) = measurement.sides {
        if mixes_percent_and_points(operands) {
            return Verdict::Abstained(
                RelationStatus::Refused(reason),
                AbstentionReason::PercentVsPp,
            );
        }
        return refused(reason);
    }
    if !additivity_allows(&claim.equation, operands) {
        return refused(RelationRefusalReason::NonAdditiveColumn);
    }
    if claim.origin.chance().get() > MAX_CHANCE {
        return refused(RelationRefusalReason::ChanceRateTooHigh);
    }
    let sides = match &measurement.sides {
        Ok(sides) => sides,
        Err(reason) => return refused(*reason),
    };
    let is_stated = is_stated(claim, operands);
    if !is_stated && is_identity_in_disguise(&claim.equation, operands) {
        return refused(RelationRefusalReason::AmbiguousOperands);
    }
    if let Some(reason) = ambiguous_operands(claim, operands) {
        return Verdict::Abstained(RelationStatus::Candidate, reason);
    }
    if measurement.holds {
        if measurement.tolerance.basis == ToleranceBasis::CustomBound
            || !claim.other_periods.supports_proof(claim.origin)
        {
            return Verdict::Status(RelationStatus::Candidate);
        }
        return if sides.residual.is_zero() {
            Verdict::Status(RelationStatus::Proven)
        } else {
            Verdict::Abstained(RelationStatus::Proven, AbstentionReason::Rounding)
        };
    }
    if let Some(reason) = explain(graph, operands, sides) {
        return Verdict::Abstained(RelationStatus::Candidate, reason);
    }
    if !is_stated || matches_with_contra_signs(claim, operands) {
        return refused(RelationRefusalReason::AmbiguousOperands);
    }
    let expected = sides.expected.exact_decimal();
    let delta = sides.residual.exact_decimal();
    match (expected, delta) {
        (Some(expected), Some(delta)) => Verdict::Discrepancy { expected, delta },
        _ => refused(RelationRefusalReason::InsufficientPrecision),
    }
}

fn additivity_allows(equation: &Equation, operands: &Operands) -> bool {
    use ColumnAdditivity::{Additive, NonAdditive, Unknown};
    if operands.all().all(|q| q.column_additivity == Additive) {
        return true;
    }
    let Equation::WeightedSum(terms) = equation else {
        return !equation.is_unweighted_sum();
    };
    if operands
        .all()
        .any(|q| matches!(q.column_additivity, NonAdditive | Unknown))
    {
        return false;
    }
    terms.iter().try_fold(Rational::ZERO, |sum, (_, factor)| {
        let weight = factor.rational()?;
        if weight <= Rational::ZERO || weight >= Rational::ONE {
            return None;
        }
        sum.add(weight)
    }) == Some(Rational::ONE)
}

fn ambiguous_operands(claim: &Claim, operands: &Operands) -> Option<AbstentionReason> {
    for (index, input) in operands.all().enumerate() {
        if operands.inputs[..index].iter().any(|other| {
            input.id == other.id
                || input.period == other.period
                    && input.label_path.has_same_labels(&other.label_path)
                    && input.selection.revision() == other.selection.revision()
        }) {
            return Some(AbstentionReason::AmbiguousQualifier);
        }
    }
    if !matches!(
        claim.equation,
        Equation::GrowthRate { .. } | Equation::XlsxFormula { .. }
    ) {
        let mut periods = operands.all().map(|q| &q.period).filter(|p| p.is_stated());
        let first = periods.next()?;
        if periods.any(|period| period.is_stated_and_differs_from(first)) {
            return Some(AbstentionReason::RestatedPeriod);
        }
    }
    None
}

fn mixes_percent_and_points(operands: &Operands) -> bool {
    let has = |wanted: &[Unit]| {
        operands
            .all()
            .any(|quantity| wanted.contains(&quantity.unit))
    };
    has(&[Unit::Percent]) && has(&[Unit::PercentagePoints, Unit::BasisPoints])
}

fn is_stated(claim: &Claim, operands: &Operands) -> bool {
    if claim.stated_by.is_some() {
        return true;
    }
    match claim.origin {
        Origin::XlsxFormula | Origin::UserDeclared => true,
        Origin::Inferred { .. } | Origin::SumCheck { .. } => {
            matches!(claim.equation, Equation::Sum(_)) && is_labelled_total(operands)
        }
    }
}

fn is_labelled_total(operands: &Operands) -> bool {
    let total = &operands.output.label_path;
    let inputs = || operands.inputs.iter().map(|input| &input.label_path);
    ends_in_total(&total.row_path) && inputs().all(|input| input.col_path == total.col_path)
        || ends_in_total(&total.col_path) && inputs().all(|input| input.row_path == total.row_path)
}

fn is_identity_in_disguise(equation: &Equation, operands: &Operands) -> bool {
    let Some(coefficients) = equation.coefficients() else {
        return false;
    };
    let counted = operands
        .inputs
        .iter()
        .zip(coefficients)
        .filter(|(input, factor)| input.value.significand() != 0 && factor.significand() != 0)
        .count();
    operands.inputs.len() > 1 && counted < 2
}

fn explain(graph: &NumberGraph, operands: &Operands, sides: &Sides) -> Option<AbstentionReason> {
    if sides
        .residual
        .abs()
        .is_some_and(|residual| residual <= sides.max_rounding_error)
    {
        return Some(AbstentionReason::Rounding);
    }
    let has_basis = |basis| {
        operands
            .all()
            .any(|quantity| quantity.period.basis() == Some(basis))
    };
    let mixes_seasonal =
        has_basis(PeriodBasis::SeasonallyAdjusted) && has_basis(PeriodBasis::NotSeasonallyAdjusted);
    let output = operands.output;
    let differs = operands
        .inputs
        .iter()
        .any(|input| input.qualifiers != output.qualifiers);
    let shares_label = operands.all().any(|quantity| {
        graph.quantities.iter().any(|other| {
            quantity.id != other.id
                && other.selection.revision() == quantity.selection.revision()
                && other.period == quantity.period
                && other.label_path.has_same_labels(&quantity.label_path)
        })
    });
    if mixes_seasonal || differs || shares_label {
        return Some(AbstentionReason::AmbiguousQualifier);
    }
    let mut bases = operands
        .all()
        .filter_map(|quantity| quantity.period.basis());
    let first = bases.next();
    let mixes_bases = bases.any(|basis| Some(basis) != first);
    mixes_bases.then_some(AbstentionReason::RestatedPeriod)
}

fn matches_with_contra_signs(claim: &Claim, operands: &Operands) -> bool {
    let signed = |quantity: &Quantity| {
        let measured = quantity.measured()?;
        match quantity.sign_convention {
            SignConvention::UnsignedContra => measured.negated(),
            _ => Some(measured),
        }
    };
    let matches = || {
        let inputs: Vec<Measured> = operands
            .inputs
            .iter()
            .map(|input| signed(input))
            .collect::<Option<_>>()?;
        let output = signed(operands.output)?;
        let sides = compare(&claim.equation, &inputs, output, &operands.output.unit)?;
        Some(sides.residual.abs()? <= sides.max_rounding_error)
    };
    matches().unwrap_or(false)
}

fn evidence(claim: &Claim, operands: &Operands, rule: &RuleId) -> NonEmpty<Evidence> {
    let quote = |quantity: &Quantity| Evidence {
        at: quantity.selection.clone(),
        rule: rule.clone(),
        quote_excerpt: QuoteExcerpt::of(&quantity.raw_text),
        source_digest: quantity.selection.revision().digest,
        note: Some(NonEmptyText::built(format!("quantity={}", quantity.id))),
    };
    let mut evidence = NonEmpty::new(quote(operands.output));
    for input in &operands.inputs {
        evidence = evidence.and(quote(input));
    }
    match &claim.stated_by {
        Some(words) => evidence.and(words.clone()),
        None => evidence,
    }
}

fn abstention(claim: &Claim, operands: &Operands, reason: AbstentionReason) -> TruthFinding {
    let mut quantities = NonEmpty::new(claim.output.clone());
    for input in &operands.inputs {
        quantities = quantities.and(input.id.clone());
    }
    TruthFinding {
        id: FindingId::of(&claim.id),
        relation: claim.id.clone(),
        kind: FindingKind::Abstained { reason, quantities },
        message: NonEmptyText::built(reason.cause().to_owned()),
        evidence: evidence(claim, operands, &reason.rule()),
    }
}

fn discrepancy(
    claim: &Claim,
    operands: &Operands,
    flag: Flag,
    expected: Decimal,
    delta: Decimal,
) -> TruthFinding {
    let message = format!(
        "The document says `{}`, which is {}. The inputs give {expected}, a difference of {delta}",
        operands.output.raw_text, operands.output.value
    );
    TruthFinding {
        id: FindingId::of(&claim.id),
        relation: claim.id.clone(),
        kind: FindingKind::Discrepancy {
            flag,
            stated: claim.output.clone(),
            expected,
            delta,
        },
        message: NonEmptyText::built(message),
        evidence: evidence(claim, operands, &DISCREPANCY),
    }
}
