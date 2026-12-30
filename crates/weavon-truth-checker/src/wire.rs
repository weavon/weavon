//! The `weavon.number_graph` JSON.

use crate::classify::{ColumnAdditivity, ScaleSource};
use crate::fixed::Fixed;
use crate::graph::{
    Finding, FindingKind, NumberGraph, Origin, Quantity, Relation, RelationKind, RelationStatus,
    Severity, Silence, period_of,
};
use crate::json::Writer;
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
        let mut w = Writer::new();
        w.obj(|w| {
            w.str_field("schema", "weavon.number_graph");
            w.str_field("schema_version", "1.0");
            w.arr_field("revisions", |w| {
                w.item(|w| write_revision(w, source));
            });
            w.arr_field("quantities", |w| {
                for item in &self.quantities {
                    w.item(|w| write_quantity(w, item, source));
                }
            });
            w.arr_field("relations", |w| {
                for item in &self.relations {
                    w.item(|w| write_relation(w, item));
                }
            });
            w.arr_field("findings", |w| {
                for item in &self.findings {
                    w.item(|w| write_finding(w, item, source));
                }
            });
        });
        w.finish()
    }
}

fn write_revision(w: &mut Writer, source: &Revision) {
    w.obj(|w| {
        w.str_field("source_id", &source.source_id);
        w.str_field("digest", &source.digest);
        w.obj_field("analysis", |w| {
            w.str_field("segmentation_version", &source.segmentation_version);
        });
    });
}

fn write_selection(w: &mut Writer, locator: &str, source: &Revision) {
    w.obj(|w| {
        w.str_field("locator", locator);
        w.key("revision");
        write_revision(w, source);
    });
}

fn exponent(value: Fixed) -> i128 {
    i128::from(value.exponent())
}

fn write_quantity(w: &mut Writer, item: &Quantity, source: &Revision) {
    w.obj(|w| {
        w.str_field("id", &item.id);
        w.key("selection");
        write_selection(w, &item.locator, source);
        w.str_field("raw_text", &item.raw_text);
        w.i128_str_field("amount_i128", item.value.units());
        w.i128_field("scale_pow10", exponent(item.value));
        w.key("unit");
        write_unit(w, &item.unit);
        w.str_field("column_additivity", additivity(item.additivity));
        w.obj_field("display_rounding", |w| {
            w.i128_field("shown_decimals", i128::from(item.rounding.shown_decimals));
            w.i128_field("header_scale_pow10", i128::from(item.rounding.header_scale));
            w.str_field(
                "scale_source",
                match item.rounding.scale_source {
                    ScaleSource::Cell => "cell",
                    ScaleSource::ColumnHeader => "column_header",
                    ScaleSource::TableHeader => "table_header",
                    ScaleSource::DocumentDefault => "document_default",
                },
            );
            w.str_field("rounding_mode", "unknown");
        });
        w.str_field(
            "sign_convention",
            match item.sign {
                SignConvention::ExplicitSign => "explicit_sign",
                SignConvention::AccountingParens => "accounting_parens",
                SignConvention::UnsignedContra => "unsigned_contra",
                SignConvention::DebitCreditSuffix => "debit_credit_suffix",
            },
        );
        w.key("label_path");
        write_label_path(w, &item.origin);
        w.key("period");
        write_period(w, &item.origin);
        w.str_field(
            "source_kind",
            match &item.origin {
                Origin::Prose => "prose_inline",
                Origin::Table { is_sheet: true, .. } => "xlsx_value",
                Origin::Table { .. } => "table_cell",
            },
        );
    });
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
                    let mut w = Writer::new();
                    write_unit(&mut w, &value.unit);
                    units.insert((r, c + 1), w.finish());
                }
            }
        }
        Ok(units)
    }
}

fn write_unit(w: &mut Writer, value: &Unit) {
    let (kind, field): (&str, Option<(&str, &str)>) = match value {
        Unit::Currency(currency) => match currency.code {
            Some(code) => ("currency", Some(("code", code))),
            None => ("currency_symbol", Some(("symbol", currency.symbol))),
        },
        Unit::Percent => ("percent", None),
        Unit::PercentagePoints => ("percentage_points", None),
        Unit::BasisPoints => ("basis_points", None),
        Unit::Index { base } => ("index", base.as_deref().map(|b| ("base", b))),
        Unit::Count { label } => ("count", Some(("label", label.as_str()))),
        Unit::Dimensionless => ("dimensionless", None),
        Unit::Other { label } => ("other", Some(("label", label.as_str()))),
    };
    w.obj(|w| {
        w.str_field("kind", kind);
        if let Some((k, v)) = field {
            w.str_field(k, v);
        }
    });
}

fn write_label_path(w: &mut Writer, origin: &Origin) {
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
    w.obj(|w| {
        w.str_field("sheet_or_table", table);
        w.arr_field("row_path", |w| {
            for s in row_path {
                w.item(|w| w.str_val(s));
            }
        });
        w.arr_field("col_path", |w| {
            for s in column_path {
                w.item(|w| w.str_val(s));
            }
        });
        if let Some(index) = occurrence {
            w.i128_field("occurrence_index", index as i128);
        }
    });
}

fn write_period(w: &mut Writer, origin: &Origin) {
    let (label, mentions) = period_of(origin);
    let Some(label) = label.filter(|_| !mentions.elements.is_empty() && !mentions.conflicts())
    else {
        w.obj(|w| w.str_field("kind", "unspecified"));
        return;
    };
    w.obj(|w| {
        w.str_field("kind", "named");
        w.str_field("label", &label);
        if let Some(year) = mentions.year() {
            w.i128_field("year", i128::from(year));
        }
        if let Some(quarter) = mentions.quarter() {
            w.i128_field("quarter", i128::from(quarter));
        }
        if let Some(month) = mentions.month() {
            w.i128_field("month", i128::from(month));
        }
        if let Some(basis) = mentions.basis {
            w.str_field(
                "basis",
                match basis {
                    Basis::Preliminary => "preliminary",
                    Basis::Revised => "revised",
                },
            );
        }
    });
}

fn write_relation(w: &mut Writer, item: &Relation) {
    w.obj(|w| {
        w.str_field("id", &item.id);
        w.str_field(
            "kind",
            match item.kind {
                RelationKind::Sum => "sum",
                RelationKind::Difference => "difference",
                RelationKind::SignedSum => "weighted_sum",
                RelationKind::Identity => "identity",
            },
        );
        w.arr_field("inputs", |w| {
            for (id, _) in &item.inputs {
                w.item(|w| w.str_val(id));
            }
        });
        w.str_field("output", &item.output);
        w.obj_field("tolerance", |w| {
            w.i128_str_field("max_abs_error_i128", item.tolerance.units());
            w.i128_field("scale_pow10", exponent(item.tolerance));
            w.str_field("basis", "sum_of_half_ulps");
        });
        w.i128_field("periods_tested", item.periods_tested as i128);
        w.i128_field("periods_held", item.periods_held as i128);
        w.f64_field("chance_match_rate", item.chance_match_rate);
        w.str_field(
            "origin",
            match item.kind {
                RelationKind::Identity => "inferred",
                _ => "sum_check",
            },
        );
        if item.kind == RelationKind::SignedSum {
            w.arr_field("coefficients", |w| {
                for (_, is_negated) in &item.inputs {
                    w.item(|w| {
                        w.obj(|w| {
                            w.i128_str_field("amount_i128", if *is_negated { -1 } else { 1 });
                            w.i128_field("scale_pow10", 0);
                        });
                    });
                }
            });
        }
        match item.status {
            RelationStatus::Proven => w.str_field("status", "proven"),
            RelationStatus::Candidate => w.str_field("status", "candidate"),
            RelationStatus::Discrepancy { residual } => {
                w.str_field("status", "discrepancy");
                w.i128_str_field("observed_residual_i128", residual.units());
                w.i128_field("observed_residual_scale_pow10", exponent(residual));
            }
            RelationStatus::Refused(reason) => {
                w.str_field("status", "refused");
                w.str_field("refusal_reason", reason.wire_name());
            }
        }
    });
}

fn write_finding(w: &mut Writer, item: &Finding, source: &Revision) {
    w.obj(|w| {
        w.str_field("id", &item.id);
        let rule = match &item.kind {
            FindingKind::Discrepancy {
                stated,
                severity,
                expected,
                delta,
            } => {
                w.str_field("finding_kind", "discrepancy");
                w.str_field("relation_id", &item.relation);
                w.str_field(
                    "severity",
                    match severity {
                        Severity::Error => "error",
                        Severity::Warning => "warning",
                    },
                );
                w.str_field("error_code", "E_TRUTH_DISCREPANCY");
                w.str_field("stated_quantity_id", stated);
                w.i128_str_field("expected_amount_i128", expected.units());
                w.i128_field("expected_scale_pow10", exponent(*expected));
                w.i128_str_field("delta_i128", delta.units());
                w.i128_field("delta_scale_pow10", exponent(*delta));
                "truth.outside_rounding_interval"
            }
            FindingKind::Abstained(silence) => {
                let (reason, rule) = match silence {
                    Silence::Rounding => ("rounding", "truth.within_rounding_interval"),
                    Silence::PercentVsPoints => ("percent_vs_pp", "truth.percent_or_points"),
                    Silence::RestatedPeriod => ("restated_period", "truth.restated_period"),
                    Silence::AmbiguousQualifier => {
                        ("ambiguous_qualifier", "truth.ambiguous_qualifier")
                    }
                };
                w.str_field("finding_kind", "abstained");
                w.str_field("relation_id", &item.relation);
                w.str_field("abstention_reason", reason);
                rule
            }
        };
        let quote: String = item.quote.chars().take(MAX_QUOTE_CHARS).collect();
        w.str_field("message", &item.message);
        w.arr_field("evidence", |w| {
            w.item(|w| {
                w.obj(|w| {
                    w.key("at");
                    write_selection(w, &item.locator, source);
                    w.str_field("rule", rule);
                    w.str_field("quote_excerpt", &quote);
                    w.str_field("source_digest", &source.digest);
                });
            });
        });
    });
}
