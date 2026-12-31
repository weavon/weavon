use crate::decimal::Decimal;
use crate::json::{Fields, Json};
use crate::names::{FindingId, NonEmpty, NonEmptyText, QuantityId, RelationId, RuleId, wire_enum};
use crate::selection::Evidence;

wire_enum! {
    /// How bad a discrepancy is.
    pub enum Severity {
        /// The check fails.
        Error => "error",
        /// The check passes with a warning.
        Warning => "warning",
    }
}

wire_enum! {
    /// The diagnostic code of a discrepancy.
    pub enum DiscrepancyCode {
        /// A plain check found it.
        Check => "E_CHECK",
        /// A check of the numbers of the text found it.
        TruthDiscrepancy => "E_TRUTH_DISCREPANCY",
    }
}

/// How a graph reports a discrepancy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Flag {
    /// How bad it is.
    pub severity: Severity,
    /// The diagnostic code.
    pub code: DiscrepancyCode,
}

wire_enum! {
    /// Why a graph does not report a difference.
    pub enum AbstentionReason {
        /// The rounding of the printed numbers explains it.
        Rounding => "rounding",
        /// One number is a percent and one is a difference of percents.
        PercentVsPp => "percent_vs_pp",
        /// The numbers are about different periods or were restated.
        RestatedPeriod => "restated_period",
        /// The numbers have different qualifiers, or a label is not unique.
        AmbiguousQualifier => "ambiguous_qualifier",
    }
}

impl AbstentionReason {
    pub(super) const fn rule(self) -> RuleId {
        RuleId::known(match self {
            AbstentionReason::Rounding => "truth.abstain_rounding",
            AbstentionReason::PercentVsPp => "truth.abstain_percent_vs_pp",
            AbstentionReason::RestatedPeriod => "truth.abstain_restated_period",
            AbstentionReason::AmbiguousQualifier => "truth.abstain_ambiguous_qualifier",
        })
    }

    pub(super) const fn cause(self) -> &'static str {
        match self {
            AbstentionReason::Rounding => {
                "The rounding of the printed numbers explains the difference"
            }
            AbstentionReason::PercentVsPp => {
                "One number is a percent and one is a difference of percents"
            }
            AbstentionReason::RestatedPeriod => {
                "The numbers are about different periods or were restated"
            }
            AbstentionReason::AmbiguousQualifier => {
                "The numbers have different qualifiers, or more than one row has the same label"
            }
        }
    }
}

/// What a check found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FindingKind {
    /// The document states a wrong number.
    Discrepancy {
        /// How the graph reports it.
        flag: Flag,
        /// The quantity with the stated number.
        stated: QuantityId,
        /// The calculated number. It is cut to at most 12 decimal places when
        /// it has no exact decimal form.
        expected: Decimal,
        /// The stated number less the calculated number. It is not zero.
        delta: Decimal,
    },
    /// There is a difference, and a rule explains it.
    Abstained {
        /// The rule.
        reason: AbstentionReason,
        /// The quantities that take part.
        quantities: NonEmpty<QuantityId>,
    },
}

/// One result for the reader of a document. Only a
/// [`NumberGraph`](super::NumberGraph) makes one.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct TruthFinding {
    /// The name of the finding. It has the same text as the relation.
    pub id: FindingId,
    /// The relation that was checked.
    pub relation: RelationId,
    /// What the check found.
    pub kind: FindingKind,
    /// The finding in one sentence.
    pub message: NonEmptyText,
    /// The numbers that take part.
    pub evidence: NonEmpty<Evidence>,
}

impl TruthFinding {
    pub(super) fn json(&self) -> Json {
        let head = |kind: &str| {
            Fields::default()
                .with("id", Json::text(&self.id))
                .with("finding_kind", Json::text(kind))
                .with("relation_id", Json::text(&self.relation))
        };
        let message = Json::text(&self.message);
        let fields = match &self.kind {
            FindingKind::Discrepancy {
                flag,
                stated,
                expected,
                delta,
            } => head("discrepancy")
                .with("severity", Json::text(flag.severity))
                .with("error_code", Json::text(flag.code))
                .with("stated_quantity_id", Json::text(stated))
                .extend(expected.fields("expected_amount_i128", "expected_scale_pow10"))
                .extend(delta.fields("delta_i128", "delta_scale_pow10"))
                .with("message", message),
            FindingKind::Abstained { reason, quantities } => head("abstained")
                .with("abstention_reason", Json::text(reason))
                .with("message", message)
                .with("quantity_ids", Json::array(quantities.iter(), Json::text)),
        };
        fields
            .with(
                "evidence",
                Json::array(self.evidence.iter(), Evidence::json),
            )
            .object()
    }
}
