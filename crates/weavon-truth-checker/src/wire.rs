//! The `weavon.number_graph` JSON.

use crate::classify::{ColumnAdditivity, ScaleSource};
use crate::fixed::Fixed;
use crate::graph::{
    Finding, FindingKind, NumberGraph, Origin, Quantity, Relation, RelationKind, RelationStatus,
    Severity, Silence, period_of,
};
use crate::json::Json;
use crate::number::SignConvention;
use crate::period::Basis;
use crate::table::Revision;
use crate::unit::Unit;

const MAX_QUOTE_CHARS: usize = 512;

impl NumberGraph {
    /// Writes the graph as a `weavon.number_graph` document.
    #[must_use]
    pub fn to_json(&self) -> String {
        let source = &self.revision;
        Json::Object(vec![
            ("schema", Json::text("weavon.number_graph")),
            ("schema_version", Json::text("1.0")),
            ("revisions", Json::Array(vec![revision(source)])),
            (
                "quantities",
                Json::list(&self.quantities, |item| quantity(item, source)),
            ),
            ("relations", Json::list(&self.relations, relation)),
            (
                "findings",
                Json::list(&self.findings, |item| finding(item, source)),
            ),
        ])
        .render()
    }
}

fn revision(source: &Revision) -> Json {
    Json::Object(vec![
        ("source_id", Json::text(&source.source_id)),
        ("digest", Json::text(&source.digest)),
        (
            "analysis",
            Json::Object(vec![(
                "segmentation_version",
                Json::text(&source.segmentation_version),
            )]),
        ),
    ])
}

fn selection(locator: &str, source: &Revision) -> Json {
    Json::Object(vec![
        ("locator", Json::text(locator)),
        ("revision", revision(source)),
    ])
}

fn count(value: usize) -> Json {
    Json::Integer(value as i128)
}

fn exponent(value: Fixed) -> Json {
    Json::Integer(value.exponent().into())
}

fn quantity(item: &Quantity, source: &Revision) -> Json {
    Json::Object(vec![
        ("id", Json::text(&item.id)),
        ("selection", selection(&item.locator, source)),
        ("raw_text", Json::text(&item.raw_text)),
        ("amount_i128", Json::text(item.value.units())),
        ("scale_pow10", exponent(item.value)),
        ("unit", unit(&item.unit)),
        ("column_additivity", Json::text(additivity(item.additivity))),
        (
            "display_rounding",
            Json::Object(vec![
                (
                    "shown_decimals",
                    Json::Integer(item.rounding.shown_decimals.into()),
                ),
                (
                    "header_scale_pow10",
                    Json::Integer(item.rounding.header_scale.into()),
                ),
                (
                    "scale_source",
                    Json::text(match item.rounding.scale_source {
                        ScaleSource::Cell => "cell",
                        ScaleSource::ColumnHeader => "column_header",
                        ScaleSource::TableHeader => "table_header",
                        ScaleSource::DocumentDefault => "document_default",
                    }),
                ),
                ("rounding_mode", Json::text("unknown")),
            ]),
        ),
        (
            "sign_convention",
            Json::text(match item.sign {
                SignConvention::ExplicitSign => "explicit_sign",
                SignConvention::AccountingParens => "accounting_parens",
                SignConvention::UnsignedContra => "unsigned_contra",
                SignConvention::DebitCreditSuffix => "debit_credit_suffix",
            }),
        ),
        ("label_path", label_path(&item.origin)),
        ("period", period(&item.origin)),
        (
            "source_kind",
            Json::text(match &item.origin {
                Origin::Prose => "prose_inline",
                Origin::Table { is_sheet: true, .. } => "xlsx_value",
                Origin::Table { .. } => "table_cell",
            }),
        ),
    ])
}

fn additivity(value: ColumnAdditivity) -> &'static str {
    match value {
        ColumnAdditivity::Additive => "additive",
        ColumnAdditivity::Ratio => "ratio",
        ColumnAdditivity::PercentChange => "percent_change",
        ColumnAdditivity::Index => "index",
        ColumnAdditivity::NonAdditive => "non_additive",
        ColumnAdditivity::Unknown => "unknown",
    }
}

impl crate::Table {
    /// Reads the unit of each numeric cell in the body, after applying the headers.
    /// Rows and columns start at zero. Column zero holds the row labels.
    pub fn cell_units(
        &self,
    ) -> Result<std::collections::BTreeMap<(usize, usize), String>, crate::InputError> {
        let grid = crate::table::Grid::read(self)?;
        let mut units = std::collections::BTreeMap::new();
        for (r, row) in grid.rows.iter().enumerate() {
            for c in 0..row.values.len() {
                if let Some(value) = grid.reading(r, c) {
                    units.insert((r, c + 1), unit(&value.unit).render());
                }
            }
        }
        Ok(units)
    }
}

fn unit(value: &Unit) -> Json {
    let tagged = |kind: &str, field: Option<(&'static str, &str)>| {
        let mut fields = vec![("kind", Json::text(kind))];
        fields.extend(field.map(|(key, value)| (key, Json::text(value))));
        Json::Object(fields)
    };
    match value {
        Unit::Currency(currency) => match currency.code {
            Some(code) => tagged("currency", Some(("code", code))),
            None => tagged("currency_symbol", Some(("symbol", currency.symbol))),
        },
        Unit::Percent => tagged("percent", None),
        Unit::PercentagePoints => tagged("percentage_points", None),
        Unit::BasisPoints => tagged("basis_points", None),
        Unit::Index { base } => tagged("index", base.as_deref().map(|base| ("base", base))),
        Unit::Count { label } => tagged("count", Some(("label", label))),
        Unit::Dimensionless => tagged("dimensionless", None),
        Unit::Other { label } => tagged("other", Some(("label", label))),
    }
}

fn label_path(origin: &Origin) -> Json {
    let (table, row_path, column_path, occurrence) = match origin {
        Origin::Prose => ("prose", [].as_slice(), [].as_slice(), None),
        Origin::Table {
            table,
            row_path,
            column_path,
            occurrence,
            ..
        } => (
            table.as_str(),
            row_path.as_slice(),
            column_path.as_slice(),
            *occurrence,
        ),
    };
    let mut fields = vec![
        ("sheet_or_table", Json::text(table)),
        ("row_path", Json::list(row_path, Json::text)),
        ("col_path", Json::list(column_path, Json::text)),
    ];
    fields.extend(occurrence.map(|index| ("occurrence_index", count(index))));
    Json::Object(fields)
}

fn period(origin: &Origin) -> Json {
    let (label, mentions) = period_of(origin);
    let Some(label) = label.filter(|_| !mentions.elements.is_empty() && !mentions.conflicts())
    else {
        return Json::Object(vec![("kind", Json::text("unspecified"))]);
    };
    let mut fields = vec![("kind", Json::text("named")), ("label", Json::text(label))];
    fields.extend(
        mentions
            .year()
            .map(|year| ("year", Json::Integer(year.into()))),
    );
    fields.extend(
        mentions
            .quarter()
            .map(|quarter| ("quarter", Json::Integer(quarter.into()))),
    );
    fields.extend(
        mentions
            .month()
            .map(|month| ("month", Json::Integer(month.into()))),
    );
    fields.extend(mentions.basis.map(|basis| {
        let name = match basis {
            Basis::Preliminary => "preliminary",
            Basis::Revised => "revised",
        };
        ("basis", Json::text(name))
    }));
    Json::Object(fields)
}

fn relation(item: &Relation) -> Json {
    let mut fields = vec![
        ("id", Json::text(&item.id)),
        (
            "kind",
            Json::text(match item.kind {
                RelationKind::Sum => "sum",
                RelationKind::Difference => "difference",
                RelationKind::SignedSum => "weighted_sum",
                RelationKind::Identity => "identity",
            }),
        ),
        ("inputs", Json::list(&item.inputs, |(id, _)| Json::text(id))),
        ("output", Json::text(&item.output)),
        (
            "tolerance",
            Json::Object(vec![
                ("max_abs_error_i128", Json::text(item.tolerance.units())),
                ("scale_pow10", exponent(item.tolerance)),
                ("basis", Json::text("sum_of_half_ulps")),
            ]),
        ),
        ("periods_tested", count(item.periods_tested)),
        ("periods_held", count(item.periods_held)),
        ("chance_match_rate", Json::Number(item.chance_match_rate)),
        (
            "origin",
            Json::text(match item.kind {
                RelationKind::Identity => "inferred",
                _ => "sum_check",
            }),
        ),
    ];
    if item.kind == RelationKind::SignedSum {
        let coefficient = |(_, is_negated): &(String, bool)| {
            Json::Object(vec![
                ("amount_i128", Json::text(if *is_negated { -1 } else { 1 })),
                ("scale_pow10", Json::Integer(0)),
            ])
        };
        fields.push(("coefficients", Json::list(&item.inputs, coefficient)));
    }
    match item.status {
        RelationStatus::Proven => fields.push(("status", Json::text("proven"))),
        RelationStatus::Candidate => fields.push(("status", Json::text("candidate"))),
        RelationStatus::Discrepancy { residual } => fields.extend([
            ("status", Json::text("discrepancy")),
            ("observed_residual_i128", Json::text(residual.units())),
            ("observed_residual_scale_pow10", exponent(residual)),
        ]),
        RelationStatus::Refused(reason) => fields.extend([
            ("status", Json::text("refused")),
            ("refusal_reason", Json::text(reason.wire_name())),
        ]),
    }
    Json::Object(fields)
}

fn finding(item: &Finding, source: &Revision) -> Json {
    let mut fields = vec![("id", Json::text(&item.id))];
    let rule = match &item.kind {
        FindingKind::Discrepancy {
            stated,
            severity,
            expected,
            delta,
        } => {
            fields.extend([
                ("finding_kind", Json::text("discrepancy")),
                ("relation_id", Json::text(&item.relation)),
                (
                    "severity",
                    Json::text(match severity {
                        Severity::Error => "error",
                        Severity::Warning => "warning",
                    }),
                ),
                ("error_code", Json::text("E_TRUTH_DISCREPANCY")),
                ("stated_quantity_id", Json::text(stated)),
                ("expected_amount_i128", Json::text(expected.units())),
                ("expected_scale_pow10", exponent(*expected)),
                ("delta_i128", Json::text(delta.units())),
                ("delta_scale_pow10", exponent(*delta)),
            ]);
            "truth.outside_rounding_interval"
        }
        FindingKind::Abstained(silence) => {
            let (reason, rule) = match silence {
                Silence::Rounding => ("rounding", "truth.within_rounding_interval"),
                Silence::PercentVsPoints => ("percent_vs_pp", "truth.percent_or_points"),
                Silence::RestatedPeriod => ("restated_period", "truth.restated_period"),
                Silence::AmbiguousQualifier => ("ambiguous_qualifier", "truth.ambiguous_qualifier"),
            };
            fields.extend([
                ("finding_kind", Json::text("abstained")),
                ("relation_id", Json::text(&item.relation)),
                ("abstention_reason", Json::text(reason)),
            ]);
            rule
        }
    };
    let quote: String = item.quote.chars().take(MAX_QUOTE_CHARS).collect();
    fields.extend([
        ("message", Json::text(&item.message)),
        (
            "evidence",
            Json::Array(vec![Json::Object(vec![
                ("at", selection(&item.locator, source)),
                ("rule", Json::text(rule)),
                ("quote_excerpt", Json::text(quote)),
                ("source_digest", Json::text(&source.digest)),
            ])]),
        ),
    ]);
    Json::Object(fields)
}
