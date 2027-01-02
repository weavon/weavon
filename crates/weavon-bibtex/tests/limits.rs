//! The deadline, the cancel token and the output limit of a conversion.

use weavon_ast::{MetaValue, Pandoc};
use weavon_core::{Context, Reader, ReaderOptions, Sources, default_extensions};
use weavon_testkit::format_tests::{
    assert_readers_stop, assert_writers_keep_the_output_limit, assert_writers_stop,
};

const READERS: &[(&str, &str)] = &[
    ("bibtex", "@book{one, title = {T}}\n"),
    ("biblatex", "@book{one, title = {T}}\n"),
    ("ris", "TY  - BOOK\nTI  - T\nER  - \n"),
    (
        "endnotexml",
        "<xml><records><record><key>k</key></record></records></xml>",
    ),
];
const WRITERS: &[&str] = &["bibtex", "biblatex"];

#[test]
fn a_reader_stops_at_the_deadline_and_at_the_cancel_token() {
    assert_readers_stop(weavon_bibtex::reader, READERS);
}

fn references() -> Pandoc {
    let entry = "@book{one, title = {A long title of a book}, year = 2001}";
    let Some(Reader::Text(reader)) = weavon_bibtex::reader("biblatex") else {
        unreachable!("no BibLaTeX reader");
    };
    let mut options = ReaderOptions::default();
    options.extensions = default_extensions("biblatex");
    let document = reader.read(&Sources::from_text(entry), &options, &mut Context::pure());
    document.unwrap_or_else(|error| unreachable!("{error}"))
}

#[test]
fn a_writer_stops_at_the_deadline_and_at_the_cancel_token() {
    let mut skipped = Pandoc::default();
    let entries = vec![
        MetaValue::MetaMap(Default::default()),
        MetaValue::MetaBool(true),
    ];
    skipped
        .meta
        .insert("references", MetaValue::MetaList(entries));
    assert_writers_stop(
        weavon_bibtex::writer,
        WRITERS,
        &[references(), Pandoc::default(), skipped],
    );
}

#[test]
fn a_writer_keeps_the_output_limit() {
    assert_writers_keep_the_output_limit(weavon_bibtex::writer, WRITERS, &references());
}
