//! Black-box comparisons with <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->. These tests run the reader in process.

#![allow(
    clippy::panic,
    clippy::unwrap_used,
    reason = "a failed step stops the test with a panic"
)]

use weavon_ast::Pandoc;
use weavon_core::{Context, Reader, ReaderOptions, Sources};
use weavon_testkit::parity::{assert_commands, assert_corpus, assert_replay, expand_tabs};

fn read(input: &str, format: &str) -> weavon_core::Result<Pandoc> {
    let Reader::Text(reader) = weavon_tabular::reader(format).unwrap() else {
        panic!()
    };
    let input = match format {
        "tsv" => input.replace('\r', ""),
        _ => expand_tabs(input),
    };
    reader.read(
        &Sources::from_text(input.as_str()),
        &ReaderOptions::default(),
        &mut Context::pure(),
    )
}

#[test]
#[ignore = "requires the conformance fixtures"]
fn conformance() {
    assert_replay(read, "csv");
    assert_replay(read, "tsv");
}

#[test]
#[ignore = "requires the Pandoc executable and the CSV corpus"]
fn csv_corpus() {
    assert_corpus(
        read,
        "csv",
        &[
            "csv-co2-co2-annmean-mlo.csv",
            "csv-co2-co2-mm-gl.csv",
            "csv-gdp.csv",
            "csv-top-economies.csv",
        ],
    );
}

#[test]
#[ignore = "requires the Pandoc executable and the command fixtures"]
fn tabular_commands() {
    assert_commands(read, "csv tsv", 3);
}
