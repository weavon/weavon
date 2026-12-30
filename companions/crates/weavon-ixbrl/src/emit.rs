//! Writes a graph as `weavon.number_graph` JSON of version 1.0.

use std::collections::{HashMap, HashSet};

use crate::aspect::{Period, Unit};
use crate::calc_linkbase::Calculation;
use crate::decimal::{Decimal, MAX_EXPONENT};
use crate::document::Revision;
use crate::evaluate::{Cause, Input, NumberGraph, Relation, Status, TruthFinding};
use crate::ixbrl::{Accuracy, Fact, Number, Place, SignConvention};
use crate::json::Json;
use crate::sha256;

/// A locator counts the `ix:nonFraction` elements of the document as its blocks.
const SEGMENTATION: &str = "ixbrl-fact-1";
const MAX_QUOTE_CHARS: usize = 512;
const MAX_ROLE_BYTES: usize = 80;

impl NumberGraph<'_> {
    /// Writes the graph as a `weavon.number_graph` document of version 1.0.
    ///
    /// The document has one quantity for each readable fact.
    #[must_use]
    pub fn to_json(&self) -> String {
        let declared = self.declared_concepts();
        let occurrences = self.occurrences();
        let quantities = self
            .filing
            .facts
            .iter()
            .enumerate()
            .filter_map(|(index, fact)| {
                let number = fact.reading.as_ref().ok()?;
                let is_declared = declared.contains(&fact.concept_id);
                Some(self.quantity(
                    index,
                    fact,
                    number,
                    is_declared,
                    occurrences.get(&index).copied(),
                ))
            });
        let mut revisions: Vec<&Revision> = self.filing.revisions.iter().collect();
        for revision in &self.calculations.revisions {
            if !revisions.contains(&revision) {
                revisions.push(revision);
            }
        }
        Json::Object(vec![
            ("schema", Json::text("weavon.number_graph")),
            ("schema_version", Json::text("1.0")),
            ("grid_source", Json::text("html")),
            ("revisions", Json::list(revisions, revision)),
            ("quantities", Json::Array(quantities.collect())),
            (
                "relations",
                Json::list(self.relations().iter().enumerate(), |(index, item)| {
                    self.relation(index, item)
                }),
            ),
            (
                "findings",
                Json::list(self.findings().iter().enumerate(), |(index, item)| {
                    self.finding_json(index, item)
                }),
            ),
        ])
        .render()
    }

    /// The concepts that a valid calculation adds up.
    fn declared_concepts(&self) -> HashSet<usize> {
        let valid = self
            .calculations
            .iter()
            .filter(|item| item.defect.is_none());
        valid
            .flat_map(|item| {
                item.parts
                    .iter()
                    .map(|part| &part.concept)
                    .chain([&item.total])
            })
            .filter_map(|concept| self.concepts.find(concept))
            .collect()
    }

    /// The position of each fact among the facts with the same label.
    fn occurrences(&self) -> HashMap<usize, usize> {
        let mut groups: HashMap<_, Vec<usize>> = HashMap::new();
        for (index, fact) in self.filing.facts.iter().enumerate() {
            if fact.reading.is_ok() {
                groups
                    .entry((fact.concept_id, fact.cell))
                    .or_default()
                    .push(index);
            }
        }
        groups
            .into_values()
            .filter(|group| group.len() > 1)
            .flat_map(|group| {
                group
                    .into_iter()
                    .enumerate()
                    .map(|(position, index)| (index, position))
            })
            .collect()
    }

    fn quantity(
        &self,
        index: usize,
        fact: &Fact,
        number: &Number,
        is_declared: bool,
        occurrence: Option<usize>,
    ) -> Json {
        let context = self.filing.context(fact);
        let unit = self.filing.unit(fact);
        let mut qualifiers: Vec<String> = context
            .into_iter()
            .flat_map(|context| context.dimensions.labels())
            .collect();
        qualifiers.dedup();
        let mut col_path: Vec<String> =
            context.iter().map(|item| item.period.to_string()).collect();
        col_path.extend(qualifiers.iter().cloned());
        qualifiers.extend(
            fact.target
                .iter()
                .map(|target| format!("ix:target={target}")),
        );
        let raw_text = if fact.raw_text.is_empty() {
            qualifiers.push("ix:blank".to_owned());
            "0"
        } else {
            &fact.raw_text
        };
        let entity = context.map_or("", |context| context.entity.identifier.as_str());
        let mut label_path = vec![
            (
                "sheet_or_table",
                Json::text(format!("Inline XBRL facts of {entity}")),
            ),
            ("row_path", Json::Array(vec![Json::text(&fact.concept)])),
            ("col_path", Json::list(col_path, Json::text)),
        ];
        label_path.extend(occurrence.map(|position| ("occurrence_index", Json::number(position))));
        let mut fields = vec![
            ("id", quantity_id(index)),
            ("selection", self.selection(fact)),
            ("raw_text", Json::text(raw_text)),
            ("amount_i128", Json::text(number.value.units())),
            ("scale_pow10", Json::number(number.value.exponent())),
            ("unit", unit.map_or_else(unknown_unit, unit_json)),
            (
                "column_additivity",
                Json::text(match unit {
                    _ if is_declared => "additive",
                    Some(unit) if !unit.denominator.is_empty() => "ratio",
                    _ => "unknown",
                }),
            ),
            ("display_rounding", display_rounding(number)),
            (
                "sign_convention",
                Json::text(match number.sign {
                    SignConvention::Explicit => "explicit_sign",
                    SignConvention::AccountingParens => "accounting_parens",
                    SignConvention::UnsignedContra => "unsigned_contra",
                }),
            ),
            ("label_path", Json::Object(label_path)),
            ("period", period(context.map(|context| context.period))),
            (
                "source_kind",
                Json::text(match fact.place {
                    Place::TableCell => "table_cell",
                    Place::Text => "prose_inline",
                    Place::Hidden => "header_or_kpi",
                }),
            ),
        ];
        if !qualifiers.is_empty() {
            fields.push(("qualifiers", Json::list(qualifiers, Json::text)));
        }
        Json::Object(fields)
    }

    fn selection(&self, fact: &Fact) -> Json {
        let source = &self.filing.revisions[fact.document];
        let mut fields = vec![
            (
                "locator",
                Json::text(format!("{}#b{}", source.source_id, fact.ordinal)),
            ),
            ("revision", revision(source)),
        ];
        if let Some(id) = &fact.id {
            let value = Json::Object(vec![("id", Json::text(id))]);
            let digest = sha256::hex(fact.raw_text.as_bytes());
            let anchor = vec![
                ("kind", Json::text("html_id")),
                ("value", value),
                ("content_sha256", Json::text(digest)),
            ];
            fields.push(("anchor", Json::Object(anchor)));
        }
        Json::Object(fields)
    }

    fn relation(&self, index: usize, item: &Relation<'_>) -> Json {
        let is_proven = matches!(item.status, Status::Proven { .. });
        let mut fields = vec![
            ("id", relation_id(index, item)),
            ("kind", Json::text("weighted_sum")),
            (
                "inputs",
                Json::list(&item.inputs, |input| quantity_id(input.fact)),
            ),
            ("output", quantity_id(item.output)),
            ("tolerance", tolerance(item.rounding_bound)),
            ("periods_tested", Json::number(1)),
            ("periods_held", Json::number(u8::from(is_proven))),
            ("chance_match_rate", Json::number("0.0")),
            ("origin", Json::text("user_declared")),
            ("coefficients", Json::list(&item.inputs, coefficient)),
            ("formula_expr", Json::text(self.formula(item.calculation))),
        ];
        match &item.status {
            Status::Proven { .. } => fields.push(("status", Json::text("proven"))),
            Status::Discrepancy { residual, .. } => fields.extend([
                ("status", Json::text("discrepancy")),
                ("observed_residual_i128", Json::text(residual.units())),
                (
                    "observed_residual_scale_pow10",
                    Json::number(residual.exponent()),
                ),
            ]),
            Status::Refused(obstacles) => fields.extend([
                ("status", Json::text("refused")),
                (
                    "refusal_reason",
                    Json::text(refusal_reason(obstacles.first().map(|item| item.cause))),
                ),
            ]),
        }
        Json::Object(fields)
    }

    /// The declared equation, for example `a:Total = a:First - a:Second`.
    fn formula(&self, calculation: &Calculation) -> String {
        let mut text = format!("{} =", self.concepts.label(&calculation.total));
        for (index, part) in calculation.parts.iter().enumerate() {
            text.push_str(match (part.weight.is_negative(), index) {
                (true, _) => " - ",
                (false, 0) => " ",
                (false, _) => " + ",
            });
            if part.weight.abs() != Decimal::ONE {
                text.push_str(&format!("{} * ", part.weight.abs()));
            }
            text.push_str(&self.concepts.label(&part.concept));
        }
        text
    }

    fn finding_json(&self, index: usize, item: &TruthFinding) -> Json {
        let id = ("id", Json::text(format!("finding{}", index + 1)));
        let (TruthFinding::Discrepancy { relation, .. } | TruthFinding::Abstained { relation, .. }) =
            item;
        let related = &self.relations()[*relation];
        let relation = ("relation_id", relation_id(*relation, related));
        let facts =
            || std::iter::once(related.output).chain(related.inputs.iter().map(|input| input.fact));
        match item {
            TruthFinding::Discrepancy {
                expected,
                delta,
                message,
                ..
            } => Json::Object(vec![
                id,
                ("finding_kind", Json::text("discrepancy")),
                relation,
                ("severity", Json::text("error")),
                ("error_code", Json::text("E_TRUTH_DISCREPANCY")),
                ("stated_quantity_id", quantity_id(related.output)),
                ("expected_amount_i128", Json::text(expected.units())),
                ("expected_scale_pow10", Json::number(expected.exponent())),
                ("delta_i128", Json::text(delta.units())),
                ("delta_scale_pow10", Json::number(delta.exponent())),
                ("message", Json::text(message)),
                (
                    "evidence",
                    Json::list(facts(), |fact| {
                        self.evidence(
                            fact,
                            "ixbrl_linkbase.outside_rounding_interval",
                            related.calculation,
                        )
                    }),
                ),
            ]),
            TruthFinding::Abstained { cause, message, .. } => Json::Object(vec![
                id,
                ("finding_kind", Json::text("abstained")),
                relation,
                ("abstention_reason", Json::text(abstention_reason(*cause))),
                ("message", Json::text(message)),
                ("quantity_ids", Json::list(facts(), quantity_id)),
                (
                    "evidence",
                    Json::Array(vec![self.evidence(
                        related.output,
                        rule(*cause),
                        related.calculation,
                    )]),
                ),
            ]),
        }
    }

    fn evidence(&self, fact: usize, rule: &str, calculation: &Calculation) -> Json {
        let fact = &self.filing.facts[fact];
        let quote = if fact.raw_text.is_empty() {
            fact.concept.to_string()
        } else {
            fact.raw_text.clone()
        };
        let quote: String = quote.chars().take(MAX_QUOTE_CHARS).collect();
        Json::Object(vec![
            ("at", self.selection(fact)),
            ("rule", Json::text(rule)),
            ("quote_excerpt", Json::text(quote)),
            (
                "source_digest",
                Json::text(&self.filing.revisions[fact.document].digest),
            ),
            (
                "note",
                Json::text(format!("{} in the role {}", fact.concept, calculation.role)),
            ),
        ])
    }
}

fn revision(source: &Revision) -> Json {
    let analysis = vec![("segmentation_version", Json::text(SEGMENTATION))];
    Json::Object(vec![
        ("source_id", Json::text(&source.source_id)),
        ("digest", Json::text(&source.digest)),
        ("analysis", Json::Object(analysis)),
    ])
}

fn quantity_id(fact: usize) -> Json {
    Json::text(format!("q{}", fact + 1))
}

/// An `id` that shows where the relation comes from, for example
/// `ixbrl_linkbase:BalanceSheet:12`.
fn relation_id(index: usize, item: &Relation<'_>) -> Json {
    let role = item.calculation.role.rsplit('/').next().unwrap_or_default();
    let role: String = role
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
        .take(MAX_ROLE_BYTES)
        .collect();
    Json::text(format!("ixbrl_linkbase:{role}:{}", index + 1))
}

fn coefficient(input: &Input) -> Json {
    Json::Object(vec![
        ("amount_i128", Json::text(input.weight.units())),
        ("scale_pow10", Json::number(input.weight.exponent())),
    ])
}

fn tolerance(bound: Decimal) -> Json {
    let basis = if bound.is_zero() {
        "exact"
    } else {
        "sum_of_half_ulps"
    };
    Json::Object(vec![
        ("max_abs_error_i128", Json::text(bound.units())),
        ("scale_pow10", Json::number(bound.exponent())),
        ("basis", Json::text(basis)),
    ])
}

/// Gives the declared accuracy in the form of a printed number, so that
/// `10^(header_scale_pow10 - shown_decimals)` is the last correct digit.
fn display_rounding(number: &Number) -> Json {
    let shown_decimals = i32::try_from(number.shown_decimals).unwrap_or(MAX_EXPONENT);
    let places = match number.accuracy {
        Accuracy::Decimals(places) => places,
        Accuracy::Exact | Accuracy::Unknown => shown_decimals.saturating_sub(number.scale),
    };
    let shown = places.saturating_add(number.scale).clamp(0, MAX_EXPONENT);
    let scale = shown
        .saturating_sub(places)
        .clamp(-MAX_EXPONENT, MAX_EXPONENT);
    // The scale can be at its limit, so the digits must fit the scale again.
    let shown = scale.saturating_add(places).clamp(0, MAX_EXPONENT);
    Json::Object(vec![
        ("shown_decimals", Json::number(shown)),
        ("header_scale_pow10", Json::number(scale)),
        ("scale_source", Json::text("cell")),
        ("rounding_mode", Json::text("unknown")),
    ])
}

fn unknown_unit() -> Json {
    tagged("other", Some(("label", "unknown".to_owned())))
}

fn unit_json(unit: &Unit) -> Json {
    if let Some(code) = unit.currency() {
        tagged("currency", Some(("code", code.to_owned())))
    } else if unit.is_shares() {
        tagged("count", Some(("label", "shares".to_owned())))
    } else if unit.is_pure() {
        tagged("dimensionless", None)
    } else {
        tagged("other", Some(("label", unit.to_string())))
    }
}

fn tagged(kind: &str, field: Option<(&'static str, String)>) -> Json {
    let mut fields = vec![("kind", Json::text(kind))];
    fields.extend(field.map(|(key, value)| (key, Json::text(value))));
    Json::Object(fields)
}

fn period(period: Option<Period>) -> Json {
    Json::Object(match period {
        Some(Period::Instant(date)) => {
            vec![("kind", Json::text("instant")), ("date", Json::text(date))]
        }
        Some(Period::Duration { start, end }) => vec![
            ("kind", Json::text("interval")),
            ("start", Json::text(start)),
            ("end", Json::text(end)),
        ],
        Some(Period::Forever) | None => vec![("kind", Json::text("unspecified"))],
    })
}

fn refusal_reason(cause: Option<Cause>) -> &'static str {
    match cause {
        Some(Cause::Unit) => "incompatible_units",
        Some(Cause::Accuracy | Cause::ExcessDigits | Cause::Overflow) => "insufficient_precision",
        Some(Cause::Missing | Cause::Unreadable) => "unevaluated_formula",
        _ => "ambiguous_operands",
    }
}

fn abstention_reason(cause: Option<Cause>) -> &'static str {
    match cause {
        None => "rounding",
        Some(Cause::Period) => "restated_period",
        Some(_) => "ambiguous_qualifier",
    }
}

fn rule(cause: Option<Cause>) -> &'static str {
    match cause {
        None => "ixbrl_linkbase.within_rounding_interval",
        Some(Cause::Circular | Cause::CircularRoles) => "ixbrl_linkbase.circular_calculation",
        Some(Cause::RepeatedPart) => "ixbrl_linkbase.repeated_part",
        Some(Cause::Unit) => "ixbrl_linkbase.different_unit",
        Some(Cause::Dimensions) => "ixbrl_linkbase.different_dimensions",
        Some(Cause::Period) => "ixbrl_linkbase.different_period",
        Some(Cause::Missing) => "ixbrl_linkbase.missing_part",
        Some(Cause::Unreadable) => "ixbrl_linkbase.unreadable_fact",
        Some(Cause::Duplicates) => "ixbrl_linkbase.inconsistent_duplicates",
        Some(Cause::Accuracy) => "ixbrl_linkbase.unknown_accuracy",
        Some(Cause::ExcessDigits) => "ixbrl_linkbase.excess_digits",
        Some(Cause::Overflow) => "ixbrl_linkbase.overflow",
    }
}
