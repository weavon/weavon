//! Which columns can be added, from their headers and their unit line.

use weavon_truth_checker::ColumnAdditivity::{
    self, Additive, Index, NonAdditive, PercentChange, Ratio, Unknown,
};
use weavon_truth_checker::{Abstention, Verdict};

use crate::support::{abstention_at, additivity_at, at, graph};

/// The class of a column with bare numbers under `header`.
fn class_of(title: &str, header: &str) -> ColumnAdditivity {
    let graph = graph(&format!(
        "table | 1 | 1\ntitle | {title}\nhead | Item | {header}\n\
         row | North | 1.2\nrow | South | 2.4\nrow | Total | 3.6"
    ));
    additivity_at(&graph, at(0, 0, 1))
}

#[test]
fn a_header_names_a_rate_even_when_the_cells_have_no_percent_sign() {
    let cases = [
        ("Percent change", PercentChange),
        ("% chg", PercentChange),
        ("YoY", PercentChange),
        ("MoM", PercentChange),
        ("QoQ", PercentChange),
        ("Annual growth", PercentChange),
        ("Change from a year ago (%)", PercentChange),
        ("Unemployment rate", Ratio),
        ("Share", Ratio),
        ("Share of total", Ratio),
        ("Gross margin", Ratio),
        ("Debt-to-equity ratio", Ratio),
        ("GDP per capita", Ratio),
        ("Percent of GDP", Ratio),
        ("Relative importance", Ratio),
        ("1982-84=100", Index),
        ("2017=100", Index),
        ("Index", Index),
        ("Average weekly hours", NonAdditive),
        ("Median household income", NonAdditive),
    ];
    for (header, expected) in cases {
        for title in ["Regions", "Regions (Millions of dollars)"] {
            assert_eq!(class_of(title, header), expected, "{header}, {title}");
        }
    }
}

#[test]
fn a_bare_change_column_is_not_added() {
    for header in ["Change", "Change from last year", "2025 to 2026"] {
        assert_ne!(class_of("Regions", header), Additive, "{header}");
    }
}

#[test]
fn a_column_needs_evidence_before_it_is_added() {
    for header in ["2026", "P1", "Value", ""] {
        assert_eq!(class_of("Regions", header), Unknown, "{header}");
    }
    for header in ["Sales ($)", "Revenue (USD million)", "Number of employees"] {
        assert_eq!(class_of("Regions", header), Additive, "{header}");
    }
}

#[test]
fn an_unproven_column_never_gives_a_discrepancy() {
    let graph = graph(
        "
table | 1 | 1
title | Regions
head | Region | P1 | P2
row | North | 1,204 | 1,310
row | South | 2,417 | 2,290
row | Total | 3,621 | 9,999
",
    );
    assert_eq!(graph.discrepancies().count(), 0);
    for column in [1, 2] {
        assert_eq!(
            abstention_at(&graph, at(0, 2, column)),
            Abstention::NonAdditiveColumn
        );
    }
}

#[test]
fn a_merged_header_applies_to_each_column_below_it() {
    let graph = graph(
        "
table | 1 | 1
title | Sales
head |  | Millions of dollars | < | Percent change | <
head | Region | 2025 | 2026 | 2025 | 2026
row | North | 1,204 | 1,310 | 1.0 | 8.8
row | South | 2,417 | 2,290 | 2.0 | -5.3
row | Total | 3,621 | 3,600 | 4.0 | -0.6
",
    );
    let classes: Vec<_> = (1..=4)
        .map(|column| additivity_at(&graph, at(0, 0, column)))
        .collect();
    assert_eq!(classes, [Additive, Additive, PercentChange, PercentChange]);
    assert_eq!(graph.verdict(at(0, 2, 1)), Some(&Verdict::Holds));
    assert_eq!(graph.verdict(at(0, 2, 2)), Some(&Verdict::Holds));
    assert_eq!(graph.discrepancies().count(), 0);
}

#[test]
fn a_percent_sign_in_the_cells_beats_a_money_caption() {
    let graph = graph(
        "
table | 1 | 1
title | (Millions of dollars)
head | Region | 2026 | Mix
row | North | 1,310 | 36.4%
row | South | 2,290 | 63.6%
row | Total | 3,600 | 90.0%
",
    );
    assert_ne!(additivity_at(&graph, at(0, 0, 2)), Additive);
    assert_eq!(graph.discrepancies().count(), 0);
}

#[test]
fn a_rate_row_in_a_money_table_is_not_an_addend() {
    let graph = graph(
        "
table | 1 | 1
title | (Millions of dollars)
head | Item | 2025 | 2026
row | Products | 1,204 | 1,310
row | Services | 2,417 | 2,290
row | Growth rate | 2,000 | 1,000
row | Total revenue | 3,621 | 3,600
",
    );
    assert_eq!(graph.discrepancies().count(), 0);
    assert_eq!(graph.verdict(at(0, 3, 1)), Some(&Verdict::Holds));
}

#[test]
fn a_percent_change_row_does_not_poison_a_level_column() {
    let graph = graph(
        "
table | 1 | 1
title | Sales (Millions of dollars)
head | Region | 2025 | 2026
row | North | 1,204 | 1,310
row | South | 2,417 | 2,290
row | Total | 3,621 | 3,600
row | Percent change | 4.2% | -0.6%
",
    );
    assert_eq!(additivity_at(&graph, at(0, 0, 1)), Additive);
    assert_eq!(additivity_at(&graph, at(0, 0, 2)), Additive);
    assert_ne!(additivity_at(&graph, at(0, 3, 1)), Additive);
    assert_eq!(graph.verdict(at(0, 2, 1)), Some(&Verdict::Holds));
    assert_eq!(graph.verdict(at(0, 2, 2)), Some(&Verdict::Holds));
    assert_eq!(graph.discrepancies().count(), 0);
}

#[test]
fn a_percent_change_section_heading_does_not_poison_level_columns() {
    let graph = graph(
        "
table | 1 | 1
title | Sales (Millions of dollars)
head | Period | North | South
row | January | 1,204 | 1,310
row | February | 2,417 | 2,290
row | Total | 3,621 | 3,600
row | Percent Change
row | Feb from Jan | 100.7% | 74.8%
",
    );
    assert_eq!(additivity_at(&graph, at(0, 0, 1)), Additive);
    assert_eq!(additivity_at(&graph, at(0, 0, 2)), Additive);
    assert_ne!(additivity_at(&graph, at(0, 4, 1)), Additive);
    assert_eq!(graph.verdict(at(0, 2, 1)), Some(&Verdict::Holds));
    assert_eq!(graph.verdict(at(0, 2, 2)), Some(&Verdict::Holds));
    assert_eq!(graph.discrepancies().count(), 0);
}

#[test]
fn a_first_row_percent_sign_still_marks_a_percent_column_non_additive() {
    let graph = graph(
        "
table | 1 | 1
title | (Millions of dollars)
head | Region | 2026 | Mix
row | North | 1,310 | 36.4%
row | South | 2,290 | 63.6
row | Total | 3,600 | 90.0
",
    );
    assert_ne!(additivity_at(&graph, at(0, 0, 2)), Additive);
    assert_eq!(graph.discrepancies().count(), 0);
}

#[test]
fn narrower_category_columns_inherit_an_explicit_table_unit_line() {
    let graph = graph(
        "
table | 1 | 1
title | New Privately-Owned Housing Units Authorized (Thousands of Units)
head |  | United States | < | < | < | Northeast | Midwest | South | West
head | Period | Total | 1 unit | 2 to 4 units | 5 units or more | Total | Total | Total | Total
row | November | 1,414 | 908 | 58 | 448 | 115 | 199 | 764 | 336
row | December | 1,482 | 892 | 53 | 537 | 165 | 213 | 734 | 370
",
    );
    for column in 1..=8 {
        assert_eq!(
            additivity_at(&graph, at(0, 0, column)),
            Additive,
            "col {column}"
        );
    }
}
