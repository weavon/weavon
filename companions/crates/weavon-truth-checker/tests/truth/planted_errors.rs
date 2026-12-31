//! Wrong totals in the real Census tables.

use weavon_truth_checker::{CellRef, Document, Fixed, Severity, Verdict, check};

use crate::planted::plant;
use crate::support::{CENSUS, at, error_at, graph, messages, millions, read};

fn with_cell(row: usize, column: usize, from: &str, to: &str) -> Document {
    let mut document = read(CENSUS);
    let cell = &mut document.tables[0].rows[row].cells[column - 1];
    assert_eq!(cell, from);
    to.clone_into(cell);
    document
}

#[test]
fn ten_million_dollars_too_much_in_total_construction() {
    let document = with_cell(0, 1, "2,215,704", "2,215,714");
    let graph = check(&document).unwrap();
    let found = error_at(&graph, at(0, 0, 1));
    assert_eq!(found.stated, millions(2_215_714));
    assert_eq!(found.expected, millions(877_659 + 1_338_045));
    assert_eq!(found.residual, Fixed::new(10_000_000, 0));
    assert_eq!(found.tolerance, Fixed::new(1_500_000, 0));
    assert_eq!(found.severity, Severity::Error);
    assert_eq!(found.sources, [at(0, 1, 1), at(0, 2, 1)]);
    assert_eq!(graph.discrepancies().count(), 1);
}

/// Every proven dollar total of Tables 1 and 2, up and down, one printed step
/// outside the rounding interval and on its edge.
#[test]
fn every_wrong_total_is_found_and_no_rounded_total_is() {
    let census = read(CENSUS);
    let printed = |table: usize, cell: &CellRef| -> i128 {
        let row = &census.tables[table].rows[cell.row];
        row.cells[cell.column - 1].replace(',', "").parse().unwrap()
    };
    let planted = plant(&census, 1).unwrap();
    let (wrong, rounded): (Vec<_>, Vec<_>) = planted.iter().partition(|one| one.is_wrong);
    assert_eq!(wrong.len(), 112);
    assert_eq!(rounded.len(), 112);
    for one in wrong {
        let Some(Verdict::Discrepancy(found)) = &one.verdict else {
            panic!("{:?} = {} gave {:?}", one.cell, one.printed, one.verdict);
        };
        let sum = found
            .sources
            .iter()
            .map(|cell| printed(one.table, cell))
            .sum();
        assert_eq!(found.expected, millions(sum), "{:?}", one.cell);
        assert_ne!(found.sources, [], "{:?}", one.cell);
        assert_eq!(found.severity, Severity::Error);
    }
    for one in rounded {
        assert_eq!(one.verdict, Some(Verdict::Holds), "{:?}", one.cell);
        assert_eq!(one.elsewhere, 0, "{:?}", one.cell);
    }
}

#[test]
fn a_wrong_addend_makes_its_total_a_discrepancy() {
    let document = with_cell(1, 2, "851,307", "851,370");
    let graph = check(&document).unwrap();
    let found = error_at(&graph, at(0, 0, 2));
    assert_eq!(found.residual, millions(-63));
    assert_eq!(graph.discrepancies().count(), 1);
}

#[test]
fn swapped_digits_in_a_long_list_are_found() {
    let document = with_cell(13, 3, "190,529", "195,029");
    let graph = check(&document).unwrap();
    let found = error_at(&graph, at(0, 2, 3));
    assert_eq!(found.residual, millions(-4_500));
    assert_eq!(graph.discrepancies().count(), 1);
}

/// With one column there is no second sum that confirms the rows, so the
/// finding is a warning.
#[test]
fn a_wrong_total_with_no_other_column_is_a_warning() {
    let graph = graph(
        "
table | 1 | 1
head | Region | Sales ($)
row | North | 1,204
row | South | 2,417
row | East | 3,008
row | Total | 6,692
",
    );
    let found = error_at(&graph, at(0, 3, 1));
    assert_eq!(found.severity, Severity::Warning);
    assert_eq!(found.expected, Fixed::new(6_629, 0));
    assert_eq!(found.residual, Fixed::new(63, 0));
    assert_eq!(messages(&graph).len(), 1);
}
