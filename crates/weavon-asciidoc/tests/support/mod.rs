//! Helpers for tests that compare AsciiDoc output with Pandoc 3.14. Each
//! expected string in those tests was produced by running the Pandoc 3.14
//! binary on the same input.

#![allow(dead_code, clippy::unwrap_used, clippy::panic)]

use weavon_asciidoc::writer;
use weavon_ast::Pandoc;
use weavon_core::{
    Context, FormatSpec, Output, Reader, ReaderOptions, Sources, WrapOption, WriterOptions,
};

pub const DIALECTS: [&str; 3] = ["asciidoc", "asciidoctor", "asciidoc_legacy"];

/// Reads HTML as `-f html+raw_html` does.
pub fn from_html(html: &str) -> Pandoc {
    let Some(Reader::Text(read)) = weavon_html_reader::reader("html") else {
        panic!("Expected a text reader.");
    };
    let mut options = ReaderOptions::default();
    options.extensions = FormatSpec::parse("html+raw_html").extensions().unwrap();
    read.read(&Sources::from_text(html), &options, &mut Context::pure())
        .unwrap()
}

/// Builds a document with one paragraph from Pandoc's native inline syntax.
pub fn from_native(inlines: &str) -> Pandoc {
    let block = weavon_native::read_block(&format!("Para [{inlines}]"), 64).unwrap();
    Pandoc {
        blocks: vec![block],
        ..Pandoc::default()
    }
}

/// Writes `doc` with `--columns=20`, ending with the newline the command
/// line adds.
pub fn write(doc: &Pandoc, format: &str, wrap: WrapOption, native: bool) -> String {
    let mut options = WriterOptions::default();
    options.extensions = FormatSpec::parse(format).extensions().unwrap();
    options.wrap_text = wrap;
    options.columns = 20;
    options.native_features = native;
    let Output::Text(text) = writer(format)
        .unwrap()
        .write(doc, &options, &mut Context::pure())
        .unwrap()
    else {
        panic!("Expected text output.");
    };
    format!("{text}\n")
}

/// Checks every dialect, in both Pandoc mode and native mode.
pub fn check(doc: &Pandoc, wrap: WrapOption, expected: &str) {
    for format in DIALECTS {
        for native in [false, true] {
            assert_eq!(
                write(doc, format, wrap, native),
                expected,
                "{format}, native: {native}"
            );
        }
    }
}
