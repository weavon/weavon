//! The deadline, the cancel token and the output limit of a conversion.

use std::time::Instant;
use weavon_ast::{Attr, Block, Inline, MetaValue, Pandoc};
use weavon_core::{
    CancelToken, Context, Error, Reader, ReaderOptions, Sources, Writer, WriterOptions,
    default_extensions,
};

const READERS: &[(&str, &str)] = &[
    (
        "ipynb",
        r#"{"cells":[{"cell_type":"markdown","metadata":{},"source":["a"]}],"metadata":{},"nbformat":4,"nbformat_minor":5}"#,
    ),
    (
        "ipynb",
        r#"{"cells":[{"cell_type":"code","metadata":{},"execution_count":null,"outputs":[],"source":["a"]}],"metadata":{},"nbformat":4,"nbformat_minor":5}"#,
    ),
    (
        "ipynb",
        r#"{"cells":[],"metadata":{},"nbformat":4,"nbformat_minor":5}"#,
    ),
];
const WRITERS: &[&str] = &["ipynb"];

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
        let Some(Reader::Text(reader)) = weavon_ipynb::reader(format) else {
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

fn document() -> Pandoc {
    let words = vec![Inline::Str("word".into()); 8];
    Pandoc {
        blocks: vec![Block::Para(words); 8],
        ..Pandoc::default()
    }
}

fn code_cell() -> Pandoc {
    let classes = vec!["cell".into(), "code".into()];
    let code = Block::code_block(Attr::default(), "a".into());
    Pandoc {
        blocks: vec![Block::div(Attr::new("", classes, Vec::new()), vec![code])],
        ..Pandoc::default()
    }
}

fn metadata() -> Pandoc {
    let mut document = Pandoc::default();
    let fields = [("key".into(), MetaValue::MetaString("value".into()))].into();
    document.meta.insert("jupyter", MetaValue::MetaMap(fields));
    document
}

#[test]
fn a_writer_stops_at_the_deadline_and_at_the_cancel_token() {
    for format in WRITERS {
        let Some(Writer::Text(writer)) = weavon_ipynb::writer(format) else {
            unreachable!("no text writer for {format}");
        };
        for (mut context, error) in stopped() {
            for document in [document(), code_cell(), Pandoc::default(), metadata()] {
                let result = writer.write(&document, &WriterOptions::default(), &mut context);
                assert_eq!(result.map(|_| ()), Err(error.clone()), "{format}");
            }
        }
    }
}

#[test]
fn a_writer_keeps_the_output_limit() {
    for format in WRITERS {
        let Some(Writer::Text(writer)) = weavon_ipynb::writer(format) else {
            unreachable!("no text writer for {format}");
        };
        let mut context = Context::pure();
        let options = WriterOptions::default();
        let document = document();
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
