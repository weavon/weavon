//! Compares the reStructuredText reader and writer with the oracle.
//! The test needs `WEAVON_ORACLE_PANDOC`, so it is ignored by default.

#![allow(
    clippy::expect_used,
    clippy::panic,
    reason = "a failed step stops the test with a panic"
)]

use weavon_ast::Pandoc;
use weavon_core::{Context, FormatSpec, Reader, ReaderOptions, Sources, Writer, WriterOptions};
use weavon_testkit::parity::{oracle_text, root};

fn read(input: &str) -> Pandoc {
    let Some(Reader::Text(reader)) = weavon_rst::reader("rst") else {
        panic!("no RST reader")
    };
    let mut options = ReaderOptions::default();
    options.extensions = FormatSpec::parse("rst")
        .extensions()
        .expect("RST extensions");
    reader
        .read(&Sources::from_text(input), &options, &mut Context::pure())
        .expect("RST")
}

fn write(doc: &Pandoc) -> String {
    let Some(Writer::Text(writer)) = weavon_rst::writer("rst") else {
        panic!("no RST writer")
    };
    writer
        .write(doc, &WriterOptions::default(), &mut Context::pure())
        .expect("RST output")
        .to_string()
}

#[test]
#[ignore = "Requires the Pandoc oracle."]
fn longtail_rst_oracle_parity() {
    let convert = |from, to, input: &str| {
        oracle_text(&["-f", from, "-t", to, "--columns=80"], input, &root()).expect("Pandoc")
    };

    for source in [
        "=======\n  Title\n=======\n\nBody.",
        "+-------+------+\n| A     | B    |\n+=======+======+\n| - one | Text |\n| - two |      |\n+-------+------+",
        ":cite:t:`{see}smith{p. 1},jones` and :cite:p:`smith`.\n\n.. bibliography:: sources.bib",
    ] {
        let expected = convert("rst", "json", source);
        let actual = read(source);
        assert_eq!(
            weavon_ast::json::from_json(&expected).expect("Pandoc JSON"),
            actual,
            "{source}"
        );
    }

    let source = "See ![alt *text*](image.png).";
    let ast = convert("markdown", "json", source);
    let expected = convert("json", "rst", &ast);
    let doc = weavon_ast::json::from_json(&ast).expect("Pandoc JSON");
    let actual = write(&doc);
    assert_eq!(expected.trim_end(), actual.trim_end());
}
