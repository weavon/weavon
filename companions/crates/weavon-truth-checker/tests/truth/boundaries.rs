//! Ambiguous financial data and numeric limits.

use weavon_truth_checker::{
    Abstention, ColumnAdditivity, FindingKind, Fixed, Interval, Origin, RelationKind,
    RelationStatus, Silence, Unit, Verdict, check,
};

use crate::support::{at, document, graph, read};

const FINANCIAL: &str = include_str!("../data/financial_boundaries.tsv");

fn total(header: &str, rows: [&str; 3]) -> weavon_truth_checker::NumberGraph {
    let [a, b, c] = rows;
    graph(&format!(
        "table | 1 | 1\ntitle | Sales (USD millions)\nhead | Region | {header}\nrow | North | {a}\nrow | South | {b}\nrow | Total | {c}"
    ))
}

#[test]
fn point_headers_override_the_money_caption() {
    for (header, unit) in [
        ("bps", Unit::BasisPoints),
        ("bp", Unit::BasisPoints),
        ("Basis points", Unit::BasisPoints),
        ("pp", Unit::PercentagePoints),
        ("PPT", Unit::PercentagePoints),
        ("percentage points", Unit::PercentagePoints),
    ] {
        let graph = total(header, ["22", "53", "40"]);
        assert_eq!(graph.discrepancies().count(), 0, "{header}");
        assert_eq!(graph.quantities()[0].unit, unit, "{header}");
        assert_eq!(
            graph.verdict(at(0, 2, 1)),
            Some(&Verdict::Abstained(Abstention::NonAdditiveColumn))
        );
    }
}

#[test]
fn a_percent_sign_keeps_its_signed_value_in_the_graph() {
    let g = check(&read(FINANCIAL)).unwrap();
    let claim = g
        .quantities()
        .iter()
        .find(|q| q.raw_text == "-12.34%")
        .unwrap();
    assert_eq!(claim.value, Fixed::new(-1234, -2));
    assert!(
        g.relations()
            .iter()
            .any(|r| r.output == claim.id && r.status == RelationStatus::Proven)
    );
    assert_eq!(g.discrepancies().count(), 0);
}

#[test]
fn a_repeated_row_does_not_identify_a_unique_operand() {
    let g = check(&read(FINANCIAL)).unwrap();
    assert!(
        g.findings()
            .iter()
            .any(|f| f.kind == FindingKind::Abstained(Silence::AmbiguousQualifier))
    );
    let rows: Vec<_> = g
        .quantities()
        .iter()
        .filter_map(|q| match q.origin {
            Origin::Table {
                cell, occurrence, ..
            } if cell.table == 2 => occurrence,
            _ => None,
        })
        .collect();
    assert_eq!(rows, [0, 1]);
    let repeated = graph(
        "table | 1 | 1\nhead | Item | USD\nrow | East | 1,200\nrow | East | 1,200\nrow | West | 2,400\nrow | Total | 4,800",
    );
    assert!(
        !repeated
            .relations()
            .iter()
            .any(|r| r.status == RelationStatus::Proven)
    );
}

#[test]
fn conflicting_periods_are_not_evidence() {
    for header in [
        "2025 / 2026",
        "Q1 Q2 2026",
        "Q1 October 2026",
        "FY2026p FY2026r",
    ] {
        let g = total(header, ["1204", "2417", "9999"]);
        assert_eq!(g.discrepancies().count(), 0, "{header}");
        let g = graph(&format!(
            "table | 1 | 1\nhead | Item | {header} ($)\nrow | Total revenue | 1,204\nprose | 2 | 1 | Total revenue was $1,204 in FY2026."
        ));
        assert!(
            !g.relations()
                .iter()
                .any(|r| r.status == RelationStatus::Proven),
            "{header}"
        );
    }
}

#[test]
fn duplicate_periods_do_not_multiply_the_evidence_for_short_numbers() {
    let g = graph(
        "table | 1 | 1\ntitle | Sales\nhead | Item | FY2025 | FY2025\nrow | Red | 14 | 14\nrow | Blue | 28 | 28\nrow | Total | 42 | 42",
    );
    assert!(
        !g.relations()
            .iter()
            .any(|r| r.status == RelationStatus::Proven)
    );
}

#[test]
fn an_explicit_column_unit_overrides_the_caption_scale() {
    let g = total("Per share amounts in dollars", ["2.11", "3.14", "4.00"]);
    let q = &g.quantities()[0];
    assert_eq!(
        q.unit,
        Unit::Currency(weavon_truth_checker::Currency {
            code: None,
            symbol: "$"
        })
    );
    assert_eq!(
        q.rounding.scale_source,
        weavon_truth_checker::ScaleSource::ColumnHeader
    );
    assert_eq!(q.rounding.header_scale, 0);
    assert_ne!(q.additivity, ColumnAdditivity::Additive);
}

#[test]
fn a_conflicting_cell_unit_does_not_relabel_its_column() {
    let g = total("2026 USD", ["€1,200", "2,400", "4,000"]);
    assert_eq!(g.discrepancies().count(), 0);
    assert_ne!(g.quantities()[0].unit, g.quantities()[1].unit);
}

#[test]
fn out_of_range_header_spans_cannot_overflow() {
    let mut doc = document("table | 1 | 1\nhead | Item | USD\nrow | Sales | 1,204");
    let cell = &mut doc.tables[0].header[0][1];
    cell.first_column = usize::MAX;
    cell.span = Some(usize::MAX);
    assert!(check(&doc).is_err());
}

#[test]
fn an_empty_header_does_not_make_an_empty_label_path_item() {
    let mut doc = document("table | 1 | 1\nhead | Item | USD\nrow | Sales | 1,204");
    doc.tables[0].header[0][1].text.clear();
    let g = check(&doc).unwrap();
    assert!(
        matches!(&g.quantities()[0].origin, Origin::Table{column_path,..} if column_path.is_empty())
    );
}

#[test]
fn invalid_intervals_cannot_determine_overlap() {
    let bad = Interval {
        center: Fixed::ZERO,
        radius: Fixed::new(-1, 0),
    };
    assert_eq!(bad.overlaps(Interval::ZERO), None);
    assert_eq!(bad.checked_add(Interval::ZERO), None);
    assert_eq!(bad.checked_neg(), None);
}

#[test]
fn minimum_integer_can_be_subtracted_when_the_difference_fits() {
    let min = Fixed::new(i128::MIN, 0);
    assert_eq!(min.checked_sub(min), Some(Fixed::ZERO));
    assert_eq!(
        Fixed::new(-1, 0).checked_sub(min),
        Some(Fixed::new(i128::MAX, 0))
    );
}

#[test]
fn an_invalid_or_unrepresentable_number_cannot_prove_a_total() {
    for bad in [
        "NaN",
        "inf",
        "-Infinity",
        "1e400",
        "+-1200",
        "++1200",
        "-+1200",
        "123456789012345678901234567890123456789",
    ] {
        let g = total("2026", [bad, "2400", "4000"]);
        assert_eq!(g.discrepancies().count(), 0, "{bad}");
        assert!(!g.quantities().iter().any(|q| q.raw_text == bad), "{bad}");
    }
}

#[test]
fn a_ratio_with_a_zero_denominator_has_no_arithmetic_relation() {
    let g = graph(
        "table | 1 | 1\nhead | Item | Revenue ($) | Cost ($) | Ratio\nrow | North | 1,204 | 0 | 3.0\nrow | South | 2,417 | 1200 | 2.0\nrow | Total | 3,621 | 1200 | 3.0",
    );
    assert_eq!(g.discrepancies().count(), 0);
    assert!(!g.relations().iter().any(|r| r.output.ends_with(".c3")
        && (r.kind == RelationKind::Identity || r.status == RelationStatus::Proven)));
}

#[test]
fn a_duplicate_operand_cannot_hide_behind_a_different_value() {
    let g = graph(
        "table | 1 | 1\nhead | Item | USD\nrow | East | 1,200\nrow | East | 2,400\nrow | East | 1,200\nrow | Total | 4,800",
    );
    assert!(
        !g.relations()
            .iter()
            .any(|r| r.status == RelationStatus::Proven)
    );
}

#[test]
fn an_amount_in_parentheses_keeps_its_accounting_sign() {
    let g = graph(
        "table | 1 | 1\nhead | Item | 2026 (USD)\nrow | Net income | (1,204)\nprose | 2 | 1 | Net income was ($1,204) in FY2026.",
    );
    assert_eq!(g.discrepancies().count(), 0);
    assert!(
        g.relations()
            .iter()
            .any(|r| r.status == RelationStatus::Proven)
    );
}

#[test]
fn point_changes_are_not_levels_in_financial_statements() {
    for name in [
        "Change (BPS)",
        "Spread (pp)",
        "Change in basis points",
        "Change (p.p.)",
    ] {
        let g = total(name, ["22", "53", "40"]);
        assert_ne!(
            g.quantities()[0].additivity,
            ColumnAdditivity::Additive,
            "{name}"
        );
    }
}

#[test]
fn inconsistent_row_periods_do_not_prove_a_total() {
    let g = graph(
        "table | 1 | 1\nhead | Item | USD\nrow | North FY2025 | 1,204\nrow | South FY2026 | 2,417\nrow | Total FY2026 | 3,621",
    );
    assert!(
        !g.relations()
            .iter()
            .any(|r| r.status == RelationStatus::Proven)
    );
}

#[test]
fn a_missing_value_cannot_become_a_proven_zero() {
    let g = graph(
        "table | 1 | 1\nhead | Item | USD\nrow | East | 1,200\nrow | North | (D)\nrow | West | 2,400\nrow | Total | 3,600",
    );
    assert!(
        !g.relations()
            .iter()
            .any(|r| r.status == RelationStatus::Proven)
    );
}

#[test]
fn a_change_column_cannot_confirm_a_grouping() {
    for header in ["% change", "bps", "pp", "Index"] {
        let g = graph(&format!(
            "table | 1 | 1\nhead | Item | Sales ($) | {header}\nrow | Total | 6,692 | 100.0\nrow | North | 1,204 | 18.2\nrow | South | 2,417 | 36.5\nrow | East | 3,008 | 45.3"
        ));
        assert_eq!(g.discrepancies().count(), 0, "{header}");
    }
}

#[test]
fn per_share_data_is_not_summed_as_money() {
    for header in [
        "EPS",
        "Diluted EPS",
        "P/E",
        "P/B",
        "Price / earnings",
        "Revenue / employee",
        "ROE",
        "ROI",
        "ROA",
    ] {
        let g = total(header, ["22", "53", "40"]);
        assert_eq!(g.discrepancies().count(), 0, "{header}");
    }
}

#[test]
fn a_range_does_not_resolve_other_conflicting_dates() {
    for header in ["April-June 2026", "April through June 2026", "2025–2026"] {
        let g = total(header, ["1204", "2417", "3621"]);
        assert!(
            g.relations()
                .iter()
                .any(|r| r.status == RelationStatus::Proven),
            "{header}"
        );
    }
    for header in [
        "April-June 2025 / 2026",
        "April-June July 2026",
        "2025 year-end 2026",
        "April-June Q1 2026",
    ] {
        let g = total(header, ["1204", "2417", "3621"]);
        assert!(
            !g.relations()
                .iter()
                .any(|r| r.status == RelationStatus::Proven),
            "{header}"
        );
    }
}
