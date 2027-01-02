//! Checks that each format crate runs on its readers and writers.

use std::path::Path;
use std::time::Instant;

use serde_json::Value;
use weavon_ast::{Block, Inline, Pandoc, json};
use weavon_core::{
    CancelToken, Context, Error, FormatSpec, LogMessage, Output, Reader, ReaderOptions, Sources,
    Verbosity, Writer, WriterOptions, default_extensions,
};

type Readers = fn(&str) -> Option<Reader>;
type Writers = fn(&str) -> Option<Writer>;

fn recorded(category: &str, suite: &str) -> Value {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance/expected");
    let path = folder.join(category).join(format!("{suite}.json"));
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn warnings(context: &Context) -> String {
    context
        .log()
        .iter()
        .filter(|message| message.level() <= Verbosity::default())
        .map(LogMessage::render)
        .collect()
}

/// Compares the document of `input` with the recorded unit `case` of the reader baseline.
pub fn assert_reads_recorded(reader: Readers, format: &str, case: &str, input: &str) {
    let Some(Reader::Text(read)) = reader(format) else {
        panic!("Expected a text reader.");
    };
    let mut options = ReaderOptions::default();
    options.extensions = FormatSpec::parse(format).extensions().unwrap();
    let mut context = Context::pure();
    let doc = read
        .read(&Sources::from_text(input), &options, &mut context)
        .unwrap();
    let recorded = &recorded("reader-baseline", format)["units"][format!("{case}#read")];
    let expected = recorded["stdout"].as_str().unwrap();
    assert_eq!(doc, json::from_json(expected).unwrap());
    assert_eq!(recorded["exit"], 0);
    assert_eq!(recorded["stderr"], warnings(&context));
}

/// Writes each recorded document of a suite that has a unit for `format`.
pub fn assert_writes_recorded(writer: Writers, category: &str, suite: &str, format: &str) {
    assert_writes_recorded_with(writer, category, suite, format, WriterOptions::default());
}

/// `assert_writes_recorded` with options. The extensions come from each unit.
pub fn assert_writes_recorded_with(
    writer: Writers,
    category: &str,
    suite: &str,
    format: &str,
    mut options: WriterOptions,
) {
    let recorded = recorded(category, suite);
    let units = recorded["units"].as_object().unwrap();
    let mut checked = 0;
    let mut failures = Vec::new();
    for (id, unit) in units {
        let Some((case, target)) = id.split_once("#write:") else {
            continue;
        };
        let spec = FormatSpec::parse(target);
        if spec.name != format {
            continue;
        }
        let ast = units[&format!("{case}#read")]["stdout"].as_str().unwrap();
        let doc = json::from_json(ast).unwrap();
        options.extensions = spec.extensions().unwrap();
        let mut context = Context::pure();
        let writer = writer(format).unwrap();
        let Output::Text(mut actual) = writer.write(&doc, &options, &mut context).unwrap() else {
            panic!("Expected text output.");
        };
        if options.template.is_none() && !actual.ends_with('\n') {
            actual.push('\n');
        }
        let mut stderr = unit["stderr"].as_str().unwrap();
        if format == "asciidoctor" {
            let deprecated = "[WARNING] Deprecated: asciidoctor. use asciidoc instead\n";
            stderr = stderr.strip_prefix(deprecated).unwrap();
        }
        assert_eq!(unit["exit"], 0, "{id}");
        assert_eq!(stderr, warnings(&context), "{id}");
        let end_to_end = &units[&format!("{case}#e2e:{target}")];
        for key in ["stdout", "exit", "stderr"] {
            assert_eq!(unit[key], end_to_end[key], "{id}");
        }
        let expected = unit["stdout"].as_str().unwrap();
        if actual != expected {
            failures.push(format!(
                "{suite}/{id}\nEXPECTED {expected:?}\nACTUAL   {actual:?}"
            ));
        }
        checked += 1;
    }
    assert!(checked > 0, "{suite}/{format}");
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

fn stopped() -> [(Context, Error); 2] {
    let mut late = Context::pure();
    late.set_deadline(Some(Instant::now()));
    let token = CancelToken::new();
    token.cancel();
    let mut cancelled = Context::pure();
    cancelled.set_cancel_token(Some(token));
    [(late, Error::Timeout), (cancelled, Error::Cancelled)]
}

/// Each reader stops at the deadline and at the cancel token. A case is a format and a text.
pub fn assert_readers_stop(reader: Readers, cases: &[(&str, &str)]) {
    for (format, text) in cases {
        let Some(Reader::Text(reader)) = reader(format) else {
            panic!("no text reader for {format}");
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

/// Eight paragraphs of eight words.
pub fn paragraphs() -> Pandoc {
    let words = vec![Inline::Str("word".into()); 8];
    Pandoc {
        blocks: vec![Block::Para(words); 8],
        ..Pandoc::default()
    }
}

/// Each writer stops at the deadline and at the cancel token.
pub fn assert_writers_stop(writer: Writers, formats: &[&str], documents: &[Pandoc]) {
    for format in formats {
        let Some(Writer::Text(writer)) = writer(format) else {
            panic!("no text writer for {format}");
        };
        for document in documents {
            for (mut context, error) in stopped() {
                let result = writer.write(document, &WriterOptions::default(), &mut context);
                assert_eq!(result.map(|_| ()), Err(error), "{format}");
            }
        }
    }
}

/// Each writer gives an output of exactly the output limit, and stops one byte below it.
pub fn assert_writers_keep_the_output_limit(writer: Writers, formats: &[&str], document: &Pandoc) {
    for format in formats {
        let Some(Writer::Text(writer)) = writer(format) else {
            panic!("no text writer for {format}");
        };
        let mut context = Context::pure();
        let options = WriterOptions::default();
        let full = writer.write(document, &options, &mut context);
        let size = full.map_or(0, |text| text.len() as u64);
        assert!(size > 40, "{format}");
        for (limit, fits) in [(size, true), (size - 1, false)] {
            context.limits.max_output_size = limit;
            let result = writer.write(document, &options, &mut context);
            assert_eq!(result.is_ok(), fits, "{format}");
        }
    }
}
