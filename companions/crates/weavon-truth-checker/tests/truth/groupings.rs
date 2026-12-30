//! Which rows a total adds up.

use std::collections::{BTreeMap, BTreeSet};

use weavon_truth_checker::{Abstention, Fixed, NumberGraph, RelationStatus, Verdict, check};

use crate::support::{
    ALCOHOL, CENSUS, CENSUS_FRAGMENTS, abstention_at, at, document, error_at, graph, messages,
    millions, read,
};

fn holds(graph: &NumberGraph, row: usize, columns: std::ops::RangeInclusive<usize>) -> bool {
    columns
        .into_iter()
        .all(|column| graph.verdict(at(0, row, column)) == Some(&Verdict::Holds))
}

#[test]
fn a_row_that_happens_to_be_a_sum_is_not_a_total() {
    for west in ["3,621 | 3,600 | 3,734", "3,621 | 3,600 | 9,999"] {
        let graph = graph(&format!(
            "
table | 1 | 1
title | (Millions of dollars)
head | Region | 2024 | 2025 | 2026
row | North | 1,204 | 1,310 | 1,422
row | South | 2,417 | 2,290 | 2,312
row | West | {west}
"
        ));
        assert_eq!(graph.relations().len(), 0);
        for column in 1..=3 {
            assert_eq!(
                abstention_at(&graph, at(0, 2, column)),
                Abstention::AmbiguousGrouping
            );
        }
    }
}

#[test]
fn each_total_label_gives_a_sum() {
    for label in [
        "Total",
        "Subtotal",
        "Grand total",
        "All items",
        "Combined",
        "Net sales",
        "Total net revenue",
        "Revenue, total",
    ] {
        let graph = graph(&format!(
            "
table | 1 | 1
title | (Millions of dollars)
head | Region | 2024 | 2025 | 2026
row | North | 1,204 | 1,310 | 1,422
row | South | 2,417 | 2,290 | 2,312
row | {label} | 3,621 | 3,600 | 3,743
"
        ));
        assert!(holds(&graph, 2, 1..=2), "{label}");
        let found = error_at(&graph, at(0, 2, 3));
        assert_eq!(found.residual, millions(9), "{label}");
    }
}

#[test]
fn a_line_above_the_numbers_marks_a_total() {
    let mut document = document(
        "
table | 1 | 1
title | (Millions of dollars)
head | Region | 2024 | 2025 | 2026
row | North | 1,204 | 1,310 | 1,422
row | South | 2,417 | 2,290 | 2,312
row | Company | 3,621 | 3,600 | 3,734
",
    );
    assert_eq!(check(&document).unwrap().relations().len(), 0);
    document.tables[0].rows[2].rule_above = true;
    assert!(holds(&check(&document).unwrap(), 2, 1..=3));
}

#[test]
fn indented_rows_add_up_to_the_row_above_them() {
    let graph = graph(
        "
table | 1 | 1
title | (Millions of dollars)
head | Region | 2023 | 2024 | 2025 | 2026
row | Europe | 3,519 | 3,621 | 3,600 | 3,743
row |   North | 1,111 | 1,204 | 1,310 | 1,422
row |   South | 2,408 | 2,417 | 2,290 | 2,312
row | Asia | 4,900 | 5,000 | 5,100 | 5,200
",
    );
    assert!(holds(&graph, 0, 1..=3));
    assert_eq!(error_at(&graph, at(0, 0, 4)).residual, millions(9));
    assert_eq!(graph.discrepancies().count(), 1);
}

const SUBTOTALS: &str = "
table | 1 | 1
title | (Millions of dollars)
head | Item | 2025 | 2026
row | Phones | 1,204 | 1,310
row | Tablets | 2,417 | 2,290
row | Total devices | 3,621 | 3,600
row | Support | 811 | 902
row | Training | 303 | 415
row | Total services | 1,114 | 1,317
row | Total revenue | 4,735 | 4,917
";

#[test]
fn a_grand_total_does_not_count_the_parts_of_its_subtotals() {
    let graph = graph(SUBTOTALS);
    for row in [2, 5, 6] {
        assert!(holds(&graph, row, 1..=2), "row {row}");
    }
}

/// The wrong subtotal breaks its own sum and the sum above it. The two
/// residuals are equal and opposite.
#[test]
fn a_wrong_subtotal_is_reported_with_both_of_its_sums() {
    let graph = graph(&SUBTOTALS.replace("1,114 | 1,317", "1,114 | 1,377"));
    assert_eq!(error_at(&graph, at(0, 5, 2)).residual, millions(60));
    assert_eq!(error_at(&graph, at(0, 6, 2)).residual, millions(-60));
}

#[test]
fn a_net_row_subtracts_its_costs() {
    let table = "
table | 1 | 1
title | (Millions of dollars)
head | Item | 2024 | 2025 | 2026
row | Revenue | 3,621 | 3,600 | 3,734
row | Cost of sales | 1,204 | 1,310 | 1,422
row | Income tax | 417 | 290 | 312
row | Net income | 2,000 | 2,000 | 2,000
";
    assert!(holds(&graph(table), 3, 1..=3));
    let wrong = graph(&table.replace("2,000 | 2,000 | 2,000", "2,000 | 2,000 | 2,100"));
    assert_eq!(error_at(&wrong, at(0, 3, 3)).residual, millions(100));
}

#[test]
fn numbers_with_different_units_are_not_added() {
    let graph = graph(
        "
table | 1 | 1
head | Region | 2024 | 2025 | 2026
row | North | $1,204 | $1,310 | $1,422
row | South | €2,417 | €2,290 | €2,312
row | Total | $3,621 | $3,600 | $9,999
",
    );
    assert_eq!(graph.discrepancies().count(), 0);
    for column in 1..=3 {
        assert_eq!(
            abstention_at(&graph, at(0, 2, column)),
            Abstention::IncompatibleUnits
        );
    }
}

#[test]
fn the_scale_of_the_header_applies_to_the_residual() {
    let graph = graph(
        "
table | 1 | 1
head | Region | 2024 ($ thousands) | 2025 ($ thousands) | 2026 ($ millions)
row | North | 1,204 | 1,310 | 1,422
row | South | 2,417 | 2,290 | 2,312
row | Total | 3,621 | 3,700 | 3,734
",
    );
    let found = error_at(&graph, at(0, 2, 2));
    assert_eq!(found.residual, Fixed::new(100, 3));
    assert_eq!(graph.verdict(at(0, 2, 3)), Some(&Verdict::Holds));
}

#[test]
fn a_total_with_an_addend_that_is_not_printed_is_not_judged() {
    let table = "
table | 1 | 1
title | (Millions of dollars)
head | Region | 2024 | 2025 | 2026
row | North | 1,204 | 1,310 | 1,422
row | South | 2,417 | (D) | 2,312
row | Total | 3,621 | 3,600 | 3,734
";
    let graph = graph(table);
    assert_eq!(graph.verdict(at(0, 2, 1)), Some(&Verdict::Holds));
    assert_eq!(
        abstention_at(&graph, at(0, 2, 2)),
        Abstention::AmbiguousGrouping
    );
}

const DASHES: &str = "
table | 1 | 1
title | (Millions of dollars)
head | Item | 2024 | 2025 | 2026
row | Police | 1,204 | 1,310 | 1,422
row | Courts | 2,417 | 2,290 | 2,312
row | Research | - | - | -
row | Total | 3,621 | 3,600 | 3,744
";

/// Research has a dash in each year, and the total is right in two of them. So
/// the dash means zero in the third year too.
#[test]
fn a_dash_is_zero_when_the_other_years_show_it() {
    let found = error_at(&graph(DASHES), at(0, 3, 3));
    assert_eq!(found.residual, millions(10));
}

#[test]
fn a_dash_in_one_year_only_can_be_a_missing_number() {
    let graph = graph(&DASHES.replace("Research | - | -", "Research | 0 | 0"));
    assert_eq!(messages(&graph), Vec::<&str>::new());
    assert_eq!(
        abstention_at(&graph, at(0, 3, 3)),
        Abstention::AmbiguousGrouping
    );
}

/// The shares show which rows belong to the total, and only the dollars can be
/// wrong.
#[test]
fn a_column_of_shares_confirms_the_parts_of_a_total() {
    let table = "
table | 1 | 1
title | Sales by region
head | Region | Sales ($) | Share (%)
row | Total | 6,692 | 100.0
row | North | 1,204 | 18.2
row | South | 2,417 | 36.5
row | East | 3,008 | 45.3
";
    let found = error_at(&graph(table), at(0, 0, 1));
    assert_eq!(found.residual, Fixed::new(63, 0));
    let wrong_share = table.replace("6,692", "6,629").replace("45.3", "54.3");
    assert_eq!(messages(&graph(&wrong_share)), Vec::<&str>::new());
}

/// The error is one step past the rounding interval. Counting Refunds as a part
/// would widen the interval, but it does not bring the sum closer.
#[test]
fn a_small_row_outside_the_total_does_not_excuse_an_error() {
    let graph = graph(
        "
table | 1 | 1
title | (Millions of dollars)
head | Item | 2024 | 2025 | 2026
row | Refunds | 0 | 0 | 0
row | Group
row | Police | 1,204 | 1,310 | 1,422
row | Courts | 2,417 | 2,290 | 2,312
row | Total group | 3,621 | 3,600 | 3,736
",
    );
    assert_eq!(error_at(&graph, at(0, 4, 3)).residual, millions(2));
}

#[test]
fn a_note_that_some_parts_are_not_shown_stops_the_finding() {
    let graph = graph(
        "
table | 1 | 1
title | (Millions of dollars)
head | Region | 2024 | 2025 | 2026
row | North | 1,204 | 1,310 | 1,422
row | South | 2,417 | 2,290 | 2,312
row | Total1 | 5,000 | 5,100 | 5,200
note | 1 | Includes regions not shown separately.
",
    );
    assert_eq!(messages(&graph), Vec::<&str>::new());
}

/// The first two totals show the pattern, and the last region has numbers in
/// two columns only. A sum that leaves this region out fails in exactly those
/// two columns.
#[test]
fn a_sum_that_misses_one_row_is_not_a_discrepancy() {
    let table = "
table | 1 | 1
title | (short tons)
head | Region | Q1 | Q2 | Q3 | Q4 | Q5
row | America Total | 3,621 | 3,600 | 3,734 | 3,901 | 4,010
row |   North | 1,204 | 1,310 | 1,422 | 1,500 | 1,610
row |   South | 2,417 | 2,290 | 2,312 | 2,401 | 2,400
row | Asia Total | 5,000 | 5,100 | 5,200 | 5,300 | 5,400
row |   East 9 of the 12 months
row |   West | 2,000 | 2,100 | 2,200 | 2,300 | 2,400
row | Oceania Total | - | - | - | 40 | 97
row |   Other | - | - | - | 40 | 97
row | Total | 8,621 | 8,700 | 8,934 | 9,241 | 9,507
";
    assert_eq!(messages(&graph(table)), Vec::<&str>::new());
}

#[test]
fn a_label_on_two_lines_does_not_hide_the_parts() {
    let graph = graph(
        "
table | 1 | 1
title | (short tons)
head | Region | 2024 | 2025 | 2026
row | Asia Total | 3,621 | 3,600 | 3,743
row |   South Korea (Republic of | 1,204 | 1,310 | 1,422
row |   Korea)
row |   Japan | 2,417 | 2,290 | 2,312
",
    );
    assert!(holds(&graph, 0, 1..=2));
    assert_eq!(error_at(&graph, at(0, 0, 3)).residual, Fixed::new(9, 0));
}

#[test]
fn a_leading_total_with_no_second_column_gives_no_warning() {
    let graph = graph(
        "
table | 1 | 1
title | (Number of patents)
head | Item | 2026
row | Patents applied for, total | 160,810
row | Patents issued | 82,010
row | Licences sold | 4,020
",
    );
    assert_eq!(messages(&graph), Vec::<&str>::new());
}

/// Removes numbers with no open inputs until none is left.
fn assert_has_no_cycle(graph: &NumberGraph) {
    let mut inputs: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for relation in graph.relations() {
        if !matches!(relation.status, RelationStatus::Refused(_)) {
            let ids = relation.inputs.iter().map(|(id, _)| id.as_str());
            inputs.entry(&relation.output).or_default().extend(ids);
        }
    }
    while !inputs.is_empty() {
        let open: BTreeSet<&str> = inputs.keys().copied().collect();
        let before = inputs.len();
        inputs.retain(|_, ids| ids.iter().any(|id| open.contains(id)));
        assert!(inputs.len() < before, "cycle in {open:?}");
    }
}

#[test]
fn no_total_depends_on_itself() {
    for text in [CENSUS, CENSUS_FRAGMENTS, ALCOHOL] {
        assert_has_no_cycle(&check(&read(text)).unwrap());
    }
    let equal_totals = "
table | 1 | 1
title | (Millions of dollars)
head | Item | 2024 | 2025 | 2026
row | Total assets | 5,000 | 6,000 | 7,000
row | Total liabilities | 2,000 | 2,500 | 3,000
row | Total equity | 3,000 | 3,500 | 4,000
row | Total liabilities and equity | 5,000 | 6,000 | 7,000
row | Other | 0 | 0 | 0
row | Total funds | 5,000 | 6,000 | 7,000
";
    let graph = graph(equal_totals);
    assert_eq!(graph.discrepancies().count(), 0);
    assert_has_no_cycle(&graph);
}

const CENSUS_NRC_SAMPLE: &str = "
table | 3 | 1
title | New Privately-Owned Housing Units Authorized in Permit-Issuing Places
title | (Thousands of Units. Detail may not add to total because of rounding.)
title | Table 1a - Seasonally adjusted annual rate
head |  | United States | < | < | < | Northeast | < | Midwest | < | South | < | West | <
head | Period | Total | 1 unit | 2 to 4 units | 5 units or more | Total | 1 unit | Total | 1 unit | Total | 1 unit | Total | 1 unit
row | 2025
row | November | 1,414 | 908 | 58 | 448 | 115 | 55 | 199 | 123 | 764 | 539 | 336 | 191
row | December | 1,482 | 892 | 53 | 537 | 165 | 58 | 213 | 124 | 734 | 509 | 370 | 201
row | 2026
row | January | 1,393 | 879 | 51 | 463 | 153 | 55 | 228 | 126 | 703 | 508 | 309 | 190
row | February | 1,540 | 929 | 50 | 561 | 158 | 50 | 220 | 130 | 782 | 553 | 380 | 196
row | Percent Change1
row | Nov. 2026 from Oct. 2026 | -8.2% | -4.4% | 6.1% | -15.9% | 2.2% | 6.4% | -22.0% | -2.7% | -5.2% | -5.3% | -9.5% | -6.0%
";

#[test]
fn horizontal_totals_prove_census_housing_breakdowns_and_catch_errors() {
    let ok = graph(CENSUS_NRC_SAMPLE);
    assert_eq!(messages(&ok), Vec::<&str>::new());
    let proven: usize = ok
        .relations()
        .iter()
        .filter(|r| r.status == RelationStatus::Proven)
        .count();
    assert_eq!(proven, 12);
    for row in [1, 2, 4, 5] {
        assert_eq!(
            ok.verdict(at(0, row, 1)),
            Some(&Verdict::Holds),
            "row {row} US Total"
        );
        assert_eq!(
            ok.verdict(at(0, row, 2)),
            Some(&Verdict::Holds),
            "row {row} US 1 unit"
        );
    }
    assert_has_no_cycle(&ok);

    let wrong_total = graph(&CENSUS_NRC_SAMPLE.replace("1,414", "1,424"));
    let found = error_at(&wrong_total, at(0, 1, 1));
    assert_eq!(found.residual, Fixed::new(10, 3));
    assert_eq!(wrong_total.discrepancies().count(), 1);

    let wrong_one_unit = graph(&CENSUS_NRC_SAMPLE.replace("| 908 |", "| 918 |"));
    let found_u1 = error_at(&wrong_one_unit, at(0, 1, 2));
    assert_eq!(found_u1.residual, Fixed::new(10, 3));
}

#[test]
fn suppressed_component_column_abstains_while_regional_horizontal_sums_still_prove() {
    let suppressed = CENSUS_NRC_SAMPLE
        .replace("| 908 | 58 |", "| 908 | S |")
        .replace("| 892 | 53 |", "| 892 | S |")
        .replace("| 879 | 51 |", "| 879 | S |")
        .replace("| 929 | 50 |", "| 929 | S |");
    let g = graph(&suppressed);
    assert_eq!(messages(&g), Vec::<&str>::new());
    let proven: usize = g
        .relations()
        .iter()
        .filter(|r| r.status == RelationStatus::Proven)
        .count();
    assert_eq!(proven, 8);
    assert_has_no_cycle(&g);
}

#[test]
fn single_row_horizontal_total_column_proves_and_non_sum_total_abstains() {
    let ok = graph(
        "
table | 1 | 1
title | Quarterly Sales (Millions of dollars)
head | Region | Q1 | Q2 | Q3 | Q4 | Total
row | North | 1,204 | 1,310 | 1,422 | 1,500 | 5,436
row | South | 2,417 | 2,290 | 2,312 | 2,401 | 9,420
row | West | 1,100 | 1,200 | 1,300 | 1,410 | 5,000
",
    );
    assert_eq!(ok.verdict(at(0, 0, 5)), Some(&Verdict::Holds));
    assert_eq!(ok.verdict(at(0, 1, 5)), Some(&Verdict::Holds));
    let found = error_at(&ok, at(0, 2, 5));
    assert_eq!(found.residual, millions(-10));
    assert_eq!(ok.discrepancies().count(), 1);

    let non_sum = graph(
        "
table | 1 | 1
title | World Wheat Supply (Million Metric Tons)
head | Country | Stocks | Production | Imports | Feed | Total | Exports
row | World | 269.86 | 799.00 | 201.58 | 156.81 | 807.97 | 210.84
row | United States | 18.95 | 53.85 | 4.07 | 3.02 | 31.06 | 22.56
row | Total Foreign | 250.91 | 745.15 | 197.51 | 153.79 | 776.92 | 188.29
",
    );
    assert_eq!(non_sum.discrepancies().count(), 0);
}
