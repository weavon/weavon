//! The deadline, the cancel token and the output limit of a conversion.

use std::time::{Duration, Instant};
use weavon_ast::{Attr, Block, Caption, Format, Inline, Pandoc};
use weavon_core::{
    CancelToken, CompatMode, Context, Error, Reader, ReaderOptions, Sources, Writer, WriterOptions,
    default_extensions,
};

const READERS: &[(&str, &str)] = &[
    ("docbook", "<article><para>a</para></article>"),
    ("jats", "<article><body><p>a</p></body></article>"),
    ("bits", "<book><book-body><p>a</p></book-body></book>"),
    (
        "fb2",
        "<FictionBook><body><section><p>a</p></section></body></FictionBook>",
    ),
];
const WRITERS: &[&str] = &[
    "docbook",
    "docbook4",
    "docbook5",
    "jats",
    "jats_archiving",
    "jats_publishing",
    "jats_articleauthoring",
    "tei",
    "fb2",
];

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
        let Some(Reader::Text(reader)) = weavon_xmlformats::reader(format) else {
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

#[test]
fn a_writer_stops_at_the_deadline_and_at_the_cancel_token() {
    for format in WRITERS {
        let Some(Writer::Text(writer)) = weavon_xmlformats::writer(format) else {
            unreachable!("no text writer for {format}");
        };
        for (mut context, error) in stopped() {
            let result = writer.write(&document(), &WriterOptions::default(), &mut context);
            assert_eq!(result.map(|_| ()), Err(error), "{format}");
        }
    }
}

#[test]
fn a_writer_keeps_the_output_limit() {
    for format in WRITERS {
        let Some(Writer::Text(writer)) = weavon_xmlformats::writer(format) else {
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

fn paragraph(text: &str) -> Block {
    Block::Para(vec![Inline::Str(text.into())])
}

fn figure_of(blocks: Vec<Block>) -> Pandoc {
    Pandoc {
        blocks: vec![Block::figure(Attr::default(), Caption::default(), blocks)],
        ..Pandoc::default()
    }
}

fn figure(blocks: usize) -> Pandoc {
    figure_of(vec![paragraph("paragraph"); blocks])
}

#[test]
fn a_docbook_figure_keeps_the_output_limit() {
    let Some(Writer::Text(writer)) = weavon_xmlformats::writer("docbook5") else {
        unreachable!("no DocBook 5 writer");
    };
    let mut context = Context::pure();
    context.limits.max_output_size = 65_536;
    let options = WriterOptions::default();
    assert!(
        writer
            .write(&figure(1_000), &options, &mut context)
            .is_err()
    );
    let mut native = Context::pure();
    native.set_compat_mode(CompatMode::Native);
    let size = |blocks, context: &mut Context| {
        let text = writer.write(&figure(blocks), &options, context);
        text.map_or(0, |text| text.matches("<para>").count())
    };
    assert_eq!(size(1_000, &mut native), 1_000);
    assert_eq!(size(3, &mut Context::pure()), 9);
}

#[test]
fn a_docbook_figure_with_blocks_that_give_no_text_ends_before_the_deadline() {
    let Some(Writer::Text(writer)) = weavon_xmlformats::writer("docbook5") else {
        unreachable!("no DocBook 5 writer");
    };
    let options = WriterOptions::default();
    let raw = Block::raw_block(Format("html".into()), "<b>".into());
    for silent in [Block::HorizontalRule, raw] {
        let write = |blocks: Vec<Block>, limit| {
            let mut context = Context::pure();
            context.limits.max_output_size = limit;
            context.set_deadline(Some(Instant::now() + Duration::from_secs(10)));
            writer.write(&figure_of(blocks), &options, &mut context)
        };
        let mut blocks = vec![silent; 40_000];
        assert_eq!(write(blocks.clone(), 1), Ok("".into()));
        blocks.push(paragraph("x"));
        let text = write(blocks, 4 << 20).map(|text| text.matches("<para>").count());
        assert_eq!(text, Ok(40_001));
    }
}

#[test]
fn a_docbook_figure_does_not_copy_hidden_parts_past_the_output_limit() {
    let Some(Writer::Text(writer)) = weavon_xmlformats::writer("docbook5") else {
        unreachable!("no DocBook 5 writer");
    };
    let mut context = Context::pure();
    context.limits.max_output_size = 65_536;
    let mut spaces = vec![Inline::Space; 20_000];
    spaces.push(Inline::Str("x".into()));
    let mut blocks = vec![Block::Para(spaces)];
    blocks.extend(vec![Block::HorizontalRule; 100]);
    let result = writer.write(&figure_of(blocks), &WriterOptions::default(), &mut context);
    assert!(result.is_err());
}
