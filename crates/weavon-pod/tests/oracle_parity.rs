//! Black-box comparisons with <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->. These tests run the reader in process.

#![allow(
    clippy::panic,
    clippy::unwrap_used,
    reason = "a failed step stops the test with a panic"
)]

use std::fs;

use weavon_ast::Pandoc;
use weavon_core::{Context, Reader, ReaderOptions, Sources};
use weavon_testkit::parity::{
    assert_commands, assert_corpus, assert_replay, check_oracle, check_read, expand_tabs, oracle,
    root, suite_dir,
};

fn read(input: &str, format: &str) -> weavon_core::Result<Pandoc> {
    let Reader::Text(reader) = weavon_pod::reader(format).unwrap() else {
        panic!()
    };
    let input = expand_tabs(input);
    reader.read(
        &Sources::from_text(input.as_str()),
        &ReaderOptions::default(),
        &mut Context::pure(),
    )
}

#[test]
#[ignore = "requires the conformance fixtures"]
fn conformance() {
    assert_replay(read, "pod");
}

#[test]
#[ignore = "requires the Pandoc executable and the POD corpus"]
fn pod_corpus() {
    assert_corpus(
        read,
        "pod",
        &[
            "perl-perlintro.pod",
            "perl-perlpod.pod",
            "perl-perlre.pod",
            "perl-perlstyle.pod",
            "perl-perlsyn.pod",
        ],
    );
}

#[test]
#[ignore = "requires the Pandoc executable and the POD fixture"]
fn pod_old_fixture() {
    let suite = suite_dir();
    let input = fs::read_to_string(suite.join("pod-reader.pod")).unwrap();
    let native = fs::read_to_string(suite.join("pod-reader.native")).unwrap();
    let expected = oracle(&["-f", "native", "-t", "json"], &native, &suite);
    assert!(expected.status.success());
    assert!(expected.stderr.is_empty());
    let diff = check_read(read, "pod", &input, 0, &expected.stdout, &[]);
    assert_eq!(diff, None);
}

#[test]
#[ignore = "requires the Pandoc executable and the command fixtures"]
fn pod_commands() {
    assert_commands(read, "pod", 2);
}

#[test]
#[ignore = "Requires the Pandoc oracle."]
fn chevron_entities() {
    let input = "=pod\n\nE<lchevron>wordE<rchevron>\n\n=cut\n";
    assert_eq!(check_oracle(read, "pod", input, &root()), None);
}
