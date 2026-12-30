//! Short forms for the tests.

use weavon_truth_checker::{
    Abstention, CellRef, ColumnAdditivity, Discrepancy, Document, Fixed, NumberGraph, Origin,
    Verdict, check,
};

use crate::fixture::parse;

pub(crate) const CENSUS: &str = include_str!("../data/census_c30.tsv");
pub(crate) const CENSUS_FRAGMENTS: &str = include_str!("../data/census_c30_fragments.tsv");
pub(crate) const ALCOHOL: &str = include_str!("../data/bls_cpi_alcohol.tsv");
pub(crate) const ALCOHOL_FRAGMENT: &str = include_str!("../data/bls_cpi_fragment.tsv");

pub(crate) fn read(text: &str) -> Document {
    parse(text).unwrap()
}

/// A document in the fixture format, with ` | ` in place of each tab.
pub(crate) fn document(lines: &str) -> Document {
    let body = lines.trim_start_matches('\n').replace(" | ", "\t");
    read(&format!("source\treport.pdf\t{}\n{body}", "0".repeat(64)))
}

pub(crate) fn graph(lines: &str) -> NumberGraph {
    check(&document(lines)).unwrap()
}

pub(crate) fn at(table: usize, row: usize, column: usize) -> CellRef {
    CellRef { table, row, column }
}

pub(crate) fn error_at(graph: &NumberGraph, cell: CellRef) -> Discrepancy {
    match graph.verdict(cell) {
        Some(Verdict::Discrepancy(found)) => found.clone(),
        other => panic!("{cell:?} is {other:?}"),
    }
}

pub(crate) fn abstention_at(graph: &NumberGraph, cell: CellRef) -> Abstention {
    match graph.verdict(cell) {
        Some(Verdict::Abstained(reason)) => *reason,
        other => panic!("{cell:?} is {other:?}"),
    }
}

pub(crate) fn additivity_at(graph: &NumberGraph, wanted: CellRef) -> ColumnAdditivity {
    graph
        .quantities()
        .iter()
        .find(|quantity| matches!(&quantity.origin, Origin::Table { cell, .. } if *cell == wanted))
        .unwrap()
        .additivity
}

pub(crate) fn messages(graph: &NumberGraph) -> Vec<&str> {
    graph
        .discrepancies()
        .map(|finding| finding.message.as_str())
        .collect()
}

pub(crate) fn millions(units: i128) -> Fixed {
    Fixed::new(units, 6)
}
