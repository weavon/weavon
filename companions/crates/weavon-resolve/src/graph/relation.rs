use crate::decimal::Decimal;
use crate::json::{Fields, Json};
use crate::names::{FormulaText, NonEmpty, Probability, QuantityId, RelationId, wire_enum};
use crate::selection::Evidence;

/// The equation that gives the output of a relation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Equation {
    /// The sum of the inputs.
    Sum(NonEmpty<QuantityId>),
    /// The sum of each input times its coefficient.
    WeightedSum(NonEmpty<(QuantityId, Decimal)>),
    /// One input less the sum of the others.
    Difference {
        /// The input to subtract from.
        from: QuantityId,
        /// The inputs to subtract.
        less: NonEmpty<QuantityId>,
    },
    /// The product of the inputs.
    Product(NonEmpty<QuantityId>),
    /// `numerator / denominator`.
    Ratio {
        /// The upper number.
        numerator: QuantityId,
        /// The lower number.
        denominator: QuantityId,
    },
    /// `(current - base) / base`.
    GrowthRate {
        /// The new number.
        current: QuantityId,
        /// The number that the change starts from.
        base: QuantityId,
    },
    /// The same number in a different place.
    Identity(QuantityId),
    /// A workbook expression with same-sheet cell references and arithmetic.
    /// The caller supplies the workbook result. The graph checks it independently.
    XlsxFormula {
        /// The formula.
        expression: FormulaText,
        /// The cells that it reads.
        inputs: NonEmpty<QuantityId>,
    },
}

impl Equation {
    /// Returns the name of the equation on the wire.
    pub const fn kind(&self) -> &'static str {
        match self {
            Equation::Sum(_) => "sum",
            Equation::WeightedSum(_) => "weighted_sum",
            Equation::Difference { .. } => "difference",
            Equation::Product(_) => "product",
            Equation::Ratio { .. } => "ratio",
            Equation::GrowthRate { .. } => "growth_rate",
            Equation::Identity(_) => "identity",
            Equation::XlsxFormula { .. } => "xlsx_formula",
        }
    }

    /// Returns the inputs in the order of the wire format.
    pub fn inputs(&self) -> Vec<&QuantityId> {
        match self {
            Equation::Sum(inputs)
            | Equation::Product(inputs)
            | Equation::XlsxFormula { inputs, .. } => inputs.iter().collect(),
            Equation::WeightedSum(terms) => terms.iter().map(|(input, _)| input).collect(),
            Equation::Difference { from, less } => {
                std::iter::once(from).chain(less.iter()).collect()
            }
            Equation::Ratio {
                numerator,
                denominator,
            } => vec![numerator, denominator],
            Equation::GrowthRate { current, base } => vec![current, base],
            Equation::Identity(input) => vec![input],
        }
    }

    pub(super) fn coefficients(&self) -> Option<Vec<Decimal>> {
        match self {
            Equation::Sum(inputs) => Some(inputs.iter().map(|_| Decimal::ONE).collect()),
            Equation::Identity(_) => Some(vec![Decimal::ONE]),
            Equation::Difference { less, .. } => {
                let minus = less.iter().map(|_| Decimal::MINUS_ONE);
                Some(std::iter::once(Decimal::ONE).chain(minus).collect())
            }
            Equation::WeightedSum(terms) => Some(terms.iter().map(|(_, factor)| *factor).collect()),
            _ => None,
        }
    }

    pub(super) const fn is_unweighted_sum(&self) -> bool {
        matches!(self, Equation::Sum(_) | Equation::Difference { .. })
    }

    pub(super) const fn is_quotient(&self) -> bool {
        matches!(self, Equation::Ratio { .. } | Equation::GrowthRate { .. })
    }
}

/// Where a relation comes from.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Origin {
    /// A solver found it in the numbers. Proof requires a positive chance
    /// estimate and a match in at least one other period.
    Inferred {
        /// The probability that random numbers match too.
        chance: Probability,
    },
    /// The check of the totals of a table found it.
    SumCheck {
        /// The probability that random numbers match too.
        chance: Probability,
    },
    /// A formula of a workbook states it.
    XlsxFormula,
    /// A person declared it.
    UserDeclared,
}

impl Origin {
    const fn name(self) -> &'static str {
        match self {
            Origin::Inferred { .. } => "inferred",
            Origin::SumCheck { .. } => "sum_check",
            Origin::XlsxFormula => "xlsx_formula",
            Origin::UserDeclared => "user_declared",
        }
    }

    pub(super) const fn chance(self) -> Probability {
        match self {
            Origin::Inferred { chance } | Origin::SumCheck { chance } => chance,
            Origin::XlsxFormula | Origin::UserDeclared => Probability::ZERO,
        }
    }
}

/// The largest difference that a relation accepts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToleranceRule {
    /// No difference.
    Exact,
    /// The difference that the rounding of the printed numbers can cause.
    DisplayRounding,
    /// A limit no larger than [`ToleranceRule::DisplayRounding`].
    /// A match under a custom limit remains a candidate.
    Custom(Decimal),
}

wire_enum! {
    /// How a tolerance was calculated.
    pub enum ToleranceBasis {
        /// It is zero.
        Exact => "exact",
        /// The sum of half of the last digit of each number.
        SumOfHalfUlps => "sum_of_half_ulps",
        /// The interval of a quotient of rounded numbers.
        RatioInterval => "ratio_interval",
        /// A different calculation.
        CustomBound => "custom_bound",
    }
}

/// A calculated tolerance.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct Tolerance {
    /// The largest difference.
    pub max_abs_error: Decimal,
    /// How it was calculated.
    pub basis: ToleranceBasis,
}

impl Tolerance {
    pub(super) const EXACT: Self = Tolerance {
        max_abs_error: Decimal::ZERO,
        basis: ToleranceBasis::Exact,
    };
}

/// The other periods that a solver tested the same equation on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OtherPeriods {
    tested: u32,
    held: u32,
}

impl OtherPeriods {
    /// No other period.
    pub const NONE: Self = OtherPeriods { tested: 0, held: 0 };

    /// Returns `tested` periods of which `held` matched, or `None` when more
    /// periods matched than were tested.
    pub const fn new(tested: u32, held: u32) -> Option<Self> {
        if held > tested {
            return None;
        }
        Some(OtherPeriods { tested, held })
    }

    pub(super) fn supports_proof(self, origin: Origin) -> bool {
        self.held == self.tested
            && match origin {
                Origin::Inferred { chance } => self.held > 0 && chance.get() > 0.0,
                Origin::SumCheck { chance } => chance.get() > 0.0,
                Origin::UserDeclared | Origin::XlsxFormula => true,
            }
    }
}

/// A claim that the graph checks.
#[derive(Debug, Clone, PartialEq)]
pub struct Claim {
    /// The name of the relation in the graph.
    pub id: RelationId,
    /// The equation.
    pub equation: Equation,
    /// The quantity that the equation gives.
    pub output: QuantityId,
    /// Where the claim comes from.
    pub origin: Origin,
    /// The largest difference to accept.
    pub tolerance: ToleranceRule,
    /// The other periods that the same equation was tested on.
    pub other_periods: OtherPeriods,
    /// The words of the document that state the relation, for example
    /// `rose 5% from 40 to 42`. A solver without such words can prove the
    /// relation, and can report that it is wrong only when the output has the
    /// label of a total.
    pub stated_by: Option<Evidence>,
}

wire_enum! {
    /// Why a relation is refused.
    pub enum RelationRefusalReason {
        /// Random numbers match too often.
        ChanceRateTooHigh => "chance_rate_too_high",
        /// The units or the header scales do not agree.
        IncompatibleUnits => "incompatible_units",
        /// The column does not permit this sum or its weights.
        NonAdditiveColumn => "non_additive_column",
        /// Different operands explain the output.
        AmbiguousOperands => "ambiguous_operands",
        /// The formula was not calculated again.
        UnevaluatedFormula => "unevaluated_formula",
        /// The calculation of the formula took too long.
        FormulaBudgetExhausted => "formula_budget_exhausted",
        /// The numbers do not fit, or a divisor can be zero.
        InsufficientPrecision => "insufficient_precision",
    }
}

/// The result of the check of a relation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RelationStatus {
    /// Each check passed.
    Proven,
    /// The numbers can match, and a check is still open.
    Candidate,
    /// The document states the relation, and its numbers do not match.
    Discrepancy {
        /// The stated number less the calculated number. It is not zero.
        observed_residual: Decimal,
    },
    /// The relation is not safe to use.
    Refused(RelationRefusalReason),
}

/// A checked relation. Only a [`NumberGraph`](super::NumberGraph) makes one.
///
/// ```compile_fail,E0616
/// use weavon_resolve::graph::Relation;
/// use weavon_resolve::QuantityId;
/// fn change_output(relation: &Relation, missing: QuantityId) {
///     let mut copy = relation.clone();
///     copy.claim.output = missing;
/// }
/// ```
#[derive(Debug, Clone, PartialEq)]
pub struct Relation {
    pub(super) claim: Claim,
    pub(super) tolerance: Tolerance,
    pub(super) holds: bool,
    pub(super) status: RelationStatus,
    pub(super) formula: Option<FormulaText>,
}

impl Relation {
    /// Returns the checked claim.
    pub const fn claim(&self) -> &Claim {
        &self.claim
    }

    /// Returns the tolerance used for this check.
    pub const fn tolerance(&self) -> Tolerance {
        self.tolerance
    }

    /// Returns whether the numbers match in this period.
    pub const fn holds(&self) -> bool {
        self.holds
    }

    /// Returns the result of the check.
    pub const fn status(&self) -> RelationStatus {
        self.status
    }

    pub(super) fn json(&self) -> Json {
        let Claim {
            id,
            equation,
            output,
            origin,
            other_periods,
            ..
        } = &self.claim;
        let coefficients = match equation {
            Equation::WeightedSum(terms) => terms
                .iter()
                .map(|(_, factor)| factor.fields("amount_i128", "scale_pow10").object())
                .collect(),
            _ => Vec::new(),
        };
        let tolerance = self
            .tolerance
            .max_abs_error
            .fields("max_abs_error_i128", "scale_pow10")
            .with("basis", Json::text(self.tolerance.basis));
        let (status, detail) = match self.status {
            RelationStatus::Proven => ("proven", Fields::default()),
            RelationStatus::Candidate => ("candidate", Fields::default()),
            RelationStatus::Discrepancy { observed_residual } => (
                "discrepancy",
                observed_residual.fields("observed_residual_i128", "observed_residual_scale_pow10"),
            ),
            RelationStatus::Refused(reason) => (
                "refused",
                Fields::default().with("refusal_reason", Json::text(reason)),
            ),
        };
        let held = i64::from(other_periods.held) + i64::from(self.holds);
        Fields::default()
            .with("id", Json::text(id))
            .with("kind", Json::text(equation.kind()))
            .with("origin", Json::text(origin.name()))
            .with("inputs", Json::array(equation.inputs(), Json::text))
            .with("output", Json::text(output))
            .with_non_empty_list("coefficients", coefficients)
            .with_some("formula_expr", self.formula.as_ref().map(Json::text))
            .with("tolerance", tolerance.object())
            .with(
                "periods_tested",
                Json::Integer(i64::from(other_periods.tested) + 1),
            )
            .with("periods_held", Json::Integer(held))
            .with_some(
                "chance_match_rate",
                (origin != &Origin::XlsxFormula).then(|| Json::Number(origin.chance().get())),
            )
            .with("status", Json::text(status))
            .extend(detail)
            .object()
    }
}
