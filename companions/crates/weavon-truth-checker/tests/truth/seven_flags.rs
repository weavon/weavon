//! The seven false alarms of the first checker, on two correct federal
//! releases. Each one is a percentage that it added up.

use weavon_truth_checker::{Abstention, CellRef, ColumnAdditivity, Verdict, check};

use crate::support::{
    ALCOHOL, ALCOHOL_FRAGMENT, CENSUS, CENSUS_FRAGMENTS, abstention_at, additivity_at, at,
    messages, read,
};

/// The flagged cells of the Census tables as the first extractor cut them.
const FRAGMENT_CELLS: [(CellRef, &str); 6] = [
    (cell(0, 0, 7), "1.7"),
    (cell(0, 0, 8), "-1.1"),
    (cell(1, 0, 7), "0.4"),
    (cell(1, 0, 8), "1.4"),
    (cell(2, 0, 7), "-2.8"),
    (cell(3, 0, 9), "1.1"),
];

/// The same six numbers in the full tables.
const FULL_CELLS: [(CellRef, &str); 6] = [
    (cell(0, 0, 7), "1.7"),
    (cell(0, 0, 8), "-1.1"),
    (cell(0, 38, 7), "0.4"),
    (cell(0, 38, 8), "1.4"),
    (cell(1, 0, 9), "-2.8"),
    (cell(1, 37, 9), "1.1"),
];

const fn cell(table: usize, row: usize, column: usize) -> CellRef {
    CellRef { table, row, column }
}

fn assert_abstains(text: &str, cells: &[(CellRef, &str)]) {
    let document = read(text);
    let graph = check(&document).unwrap();
    assert_eq!(messages(&graph), Vec::<&str>::new());
    for (cell, printed) in cells {
        let row = &document.tables[cell.table].rows[cell.row];
        assert_eq!(row.cells[cell.column - 1], *printed, "{cell:?}");
        assert_eq!(
            abstention_at(&graph, *cell),
            Abstention::NonAdditiveColumn,
            "{cell:?}"
        );
    }
}

#[test]
fn the_six_census_percentages_are_not_added_in_the_damaged_grids() {
    assert_abstains(CENSUS_FRAGMENTS, &FRAGMENT_CELLS);
}

#[test]
fn the_six_census_percentages_are_not_added_in_the_full_tables() {
    assert_abstains(CENSUS, &FULL_CELLS);
}

#[test]
fn whiskey_is_not_a_total() {
    assert_abstains(ALCOHOL_FRAGMENT, &[(at(0, 6, 5), "-0.4")]);
    assert_abstains(ALCOHOL, &[(at(0, 4, 5), "-0.4")]);
}

#[test]
fn the_full_headers_give_the_kind_of_each_column() {
    let census = check(&read(CENSUS)).unwrap();
    for (cell, _) in FULL_CELLS {
        assert_eq!(
            additivity_at(&census, cell),
            ColumnAdditivity::PercentChange
        );
        assert_eq!(
            additivity_at(&census, at(cell.table, cell.row, 1)),
            ColumnAdditivity::Additive
        );
    }
    let alcohol = check(&read(ALCOHOL)).unwrap();
    assert_eq!(
        additivity_at(&alcohol, at(0, 0, 1)),
        ColumnAdditivity::Ratio
    );
    for column in 2..=6 {
        assert_eq!(
            additivity_at(&alcohol, at(0, 0, column)),
            ColumnAdditivity::PercentChange
        );
    }
}

#[test]
fn a_lost_percent_header_does_not_make_the_column_additive() {
    let without_header: String = CENSUS
        .lines()
        .map(|line| {
            let line = line.replace("Percent change Oct 2026 from -\t<", "\t");
            line.replace("\tPercent change", "\t") + "\n"
        })
        .collect();
    assert!(!without_header.contains("Percent change"));
    assert_abstains(&without_header, &FULL_CELLS);
}

#[test]
fn the_dollar_columns_of_the_same_rows_are_checked() {
    let graph = check(&read(CENSUS)).unwrap();
    for column in 1..=6 {
        for row in [0, 2, 38] {
            let cell = at(0, row, column);
            assert_eq!(graph.verdict(cell), Some(&Verdict::Holds), "{cell:?}");
        }
    }
}
