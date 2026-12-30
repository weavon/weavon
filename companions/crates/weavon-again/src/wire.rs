use crate::{
    NumberGraph, Proposal, RefusalReason, Resolution, Revision, Rounding, SemanticKey, Unit,
    decimal::Display,
    json::{Json, object},
    rollover::Observation,
};
use Json::{Array as array, Integer as int};
fn s(value: impl ToString) -> Json {
    Json::string(value)
}

pub(crate) fn revision(r: &Revision) -> Json {
    object([
        ("source_id", s(&r.source)),
        ("digest", s(r.digest)),
        (
            "analysis",
            object([("segmentation_version", s(&r.analysis))]),
        ),
    ])
}
fn selection(r: &Revision, part: &str) -> Json {
    object([
        ("locator", s(format!("{}#{part}", r.source))),
        ("revision", revision(r)),
        ("expected_digest", s(r.digest)),
    ])
}
pub(crate) fn labels(k: &SemanticKey) -> Json {
    object([
        ("sheet_or_table", s(&k.sheet)),
        ("row_path", array(k.row_label_path.iter().map(s).collect())),
        ("col_path", array(k.col_label_path.iter().map(s).collect())),
    ])
}
pub(crate) fn unit(u: &Unit) -> Json {
    match u {
        Unit::Currency(c) => object([("kind", s("currency")), ("code", s(c))]),
        Unit::Count(label) => object([("kind", s("count")), ("label", s(label))]),
        Unit::Other(label) => object([("kind", s("other")), ("label", s(label))]),
        Unit::Percent => object([("kind", s("percent"))]),
        Unit::PercentagePoints => object([("kind", s("percentage_points"))]),
        Unit::BasisPoints => object([("kind", s("basis_points"))]),
        Unit::Dimensionless => object([("kind", s("dimensionless"))]),
    }
}
pub(crate) fn rounding(d: &Display) -> Json {
    object([
        ("shown_decimals", int(d.decimals.into())),
        ("header_scale_pow10", int(d.scale.into())),
        (
            "scale_source",
            s(if d.inline {
                "cell"
            } else if d.scale != 0 {
                "table_header"
            } else {
                "document_default"
            }),
        ),
        (
            "rounding_mode",
            s(match d.rounding {
                Rounding::HalfAway => "half_away_from_zero",
                Rounding::HalfEven => "half_even",
                Rounding::Truncate => "truncate",
            }),
        ),
    ])
}
impl Observation {
    fn quantity(&self) -> Json {
        let n = &self.number;
        object([
            ("id", s(&self.id)),
            ("selection", selection(&self.revision, &self.part)),
            ("raw_text", s(&n.raw)),
            ("amount_i128", s(n.value.amount)),
            ("scale_pow10", int(n.value.scale.into())),
            ("unit", unit(&n.display.unit)),
            ("column_additivity", s("unknown")),
            ("display_rounding", rounding(&n.display)),
            (
                "sign_convention",
                s(if n.display.accounting {
                    "accounting_parens"
                } else {
                    "explicit_sign"
                }),
            ),
            ("label_path", labels(&self.key)),
            (
                "period",
                object([("kind", s("named")), ("label", s(&self.period))]),
            ),
            ("source_kind", s(self.kind)),
        ])
    }
    fn evidence(&self) -> Json {
        object([
            ("at", selection(&self.revision, &self.part)),
            (
                "rule",
                s(if self.kind.starts_with("xlsx") {
                    "again.semantic_key"
                } else {
                    "again.report_slot"
                }),
            ),
            ("quote_excerpt", s(&self.quote)),
            ("source_digest", s(self.revision.digest)),
            ("note", s(&self.period)),
        ])
    }
}
impl NumberGraph {
    /// Serialize RFC 2 quantities for both sides of the proposed link.
    pub fn to_json(&self) -> String {
        object([
            ("schema", s("weavon.number_graph")),
            ("schema_version", s("1.0")),
            ("grid_source", s("mixed")),
            (
                "revisions",
                array(self.revisions.iter().map(revision).collect()),
            ),
            (
                "quantities",
                array(self.quantities.iter().map(Observation::quantity).collect()),
            ),
            ("relations", array(vec![])),
            ("findings", array(vec![])),
        ])
        .render()
    }
}
impl Proposal {
    fn op(&self) -> Json {
        let slot = &self.target;
        object([
            ("op", s("set-number")),
            ("at", selection(&slot.revision, &slot.part)),
            ("quantity_id", s(&slot.id)),
            ("old_raw_text", s(&slot.number.raw)),
            ("new_raw_text", s(&self.replacement)),
            ("amount_i128", s(self.amount.amount)),
            ("scale_pow10", int(self.amount.scale.into())),
            ("unit", unit(&slot.number.display.unit)),
        ])
    }
    fn evidence_json(&self) -> Json {
        array(self.evidence.iter().map(Observation::evidence).collect())
    }
    fn candidate(&self, index: usize) -> Json {
        let key = &self.binding.key;
        let summary = format!(
            "{} / {} / {} ({})",
            key.sheet,
            key.row_label_path.join(" / "),
            key.col_label_path.join(" / "),
            self.replacement
        );
        object([
            ("candidate_id", s(format!("binding-{}", index + 1))),
            ("summary", s(summary)),
            ("op", self.op()),
            ("evidence", self.evidence_json()),
        ])
    }
}
impl RefusalReason {
    pub(crate) fn fields(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::SignatureOrAttestationForbidden => (
                "signature_or_attestation_forbidden",
                "E_SIGNATURE_FORBIDDEN",
                "A person must sign or initial this field.",
            ),
            Self::AttestationRequired => (
                "attestation_required",
                "E_ATTESTATION_REQUIRED",
                "A person must complete this field.",
            ),
            Self::MissingRequiredSource => (
                "missing_required_source",
                "E_SOURCE_MISSING",
                "The report or source quantity is missing.",
            ),
            Self::StaleRevision => (
                "stale_revision",
                "E_ADDRESS_STALE",
                "Check the file revisions and reporting period.",
            ),
            Self::NoMatch => (
                "no_match",
                "E_NO_MATCH",
                "Check the labels, table shape, unit, scale, and precision.",
            ),
            Self::StaleCache => (
                "stale_cache",
                "E_STALE_CACHE",
                "Recalculate the workbook before using this value.",
            ),
            Self::FormulaBudgetExhausted => (
                "formula_budget_exhausted",
                "E_FORMULA_BUDGET",
                "The evaluator reached its calculation limit.",
            ),
            Self::UnevaluatedFormula => (
                "unevaluated_formula",
                "E_FORMULA_UNEVALUATED",
                "The formula has no evaluated value.",
            ),
            Self::AmbiguousMatch => (
                "ambiguous_match",
                "E_AMBIGUOUS",
                "More than one cell has the same label path.",
            ),
        }
    }
}
impl Resolution {
    /// Serialize a single RFC 1 record.
    pub fn to_json(&self) -> String {
        let mut fields = vec![
            ("schema", s("weavon.resolution")),
            ("schema_version", s("1.0")),
            ("command", s("again")),
        ];
        match self {
            Self::Unique(p) => {
                let mut revs = vec![revision(&p.target.revision)];
                if let Some(current) = p.evidence.last() {
                    revs.push(revision(&current.revision))
                }
                fields.extend([
                    ("outcome", s("unique")),
                    ("op", p.op()),
                    ("evidence", p.evidence_json()),
                    ("preconditions", array(revs)),
                ]);
            }
            Self::Ask(candidates) => {
                fields.extend([
                    ("outcome", s("ask")),
                    (
                        "prompt",
                        s("Which workbook value should update this number?"),
                    ),
                    (
                        "ambiguity_code",
                        s(if candidates.len() > 1 {
                            "multiple_matches"
                        } else {
                            "unverified_binding"
                        }),
                    ),
                    (
                        "candidates",
                        array(
                            candidates
                                .iter()
                                .enumerate()
                                .map(|(i, p)| p.candidate(i))
                                .collect(),
                        ),
                    ),
                ]);
            }
            Self::Refused(r) => {
                let (reason, code, message) = r.reason.fields();
                fields.extend([
                    ("outcome", s("refused")),
                    ("reason", s(reason)),
                    ("error_code", s(code)),
                    ("message", s(message)),
                ]);
                if let Some(slot) = &r.target {
                    fields.push(("at", selection(&slot.revision, &slot.part)))
                }
            }
        }
        Json::Object(fields.into_iter().map(|(k, v)| (k.into(), v)).collect()).render()
    }
    /// Serialize one line, including its final newline.
    pub fn to_jsonl(&self) -> String {
        let mut line = self.to_json();
        line.push('\n');
        line
    }
}
