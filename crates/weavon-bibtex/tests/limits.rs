//! The deadline, the cancel token and the output limit of a conversion.

use std::time::Instant;
use weavon_ast::{MetaValue, Pandoc};
use weavon_core::{
    CancelToken, Context, Error, Reader, ReaderOptions, Sources, Writer, WriterOptions,
    default_extensions,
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

fn stopped() -> [(Context, Error); 2] {
    let mut late = Context::pure();
    late.set_deadline(Some(Instant::now()));
    let token = CancelToken::new();
    token.cancel();
    let mut cancelled = Context::pure();
    cancelled.set_cancel_token(Some(token));
    [(late, Error::Timeout), (cancelled, Error::Cancelled)]
}

#[test]
fn a_reader_stops_at_the_deadline_and_at_the_cancel_token() {
    for (format, text) in READERS {
        let Some(Reader::Text(reader)) = weavon_bibtex::reader(format) else {
            unreachable!("no text reader for {format}");
        };
        let mut options = ReaderOptions::default();
        options.extensions = default_extensions(format);
        for spans in [false, true] {
            for (mut context, error) in stopped() {
                context.set_track_source_spans(spans);
                let result = reader.read(&Sources::from_text(*text), &options, &mut context);
                assert_eq!(result.map(|_| ()), Err(error), "{format}");
            }
        }
    }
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
    for format in WRITERS {
        let Some(Writer::Text(writer)) = weavon_bibtex::writer(format) else {
            unreachable!("no text writer for {format}");
        };
        let mut skipped = Pandoc::default();
        let entries = vec![
            MetaValue::MetaMap(Default::default()),
            MetaValue::MetaBool(true),
        ];
        skipped
            .meta
            .insert("references", MetaValue::MetaList(entries));
        for document in [references(), Pandoc::default(), skipped] {
            for (mut context, error) in stopped() {
                let result = writer.write(&document, &WriterOptions::default(), &mut context);
                assert_eq!(result.map(|_| ()), Err(error), "{format}");
            }
        }
    }
}

#[test]
fn a_writer_keeps_the_output_limit() {
    for format in WRITERS {
        let Some(Writer::Text(writer)) = weavon_bibtex::writer(format) else {
            unreachable!("no text writer for {format}");
        };
        let mut context = Context::pure();
        let options = WriterOptions::default();
        let document = references();
        let full = writer.write(&document, &options, &mut context);
        let size = full.map_or(0, |text| text.len() as u64);
        assert!(size > 40, "{format}");
        context.limits.max_output_size = size;
        assert!(
            writer.write(&document, &options, &mut context).is_ok(),
            "{format}"
        );
        context.limits.max_output_size = size - 1;
        assert!(
            writer.write(&document, &options, &mut context).is_err(),
            "{format}"
        );
    }
}
