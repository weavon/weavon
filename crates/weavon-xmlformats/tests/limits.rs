//! The deadline, the cancel token and the output limit of a conversion.

use std::time::{Duration, Instant};
use weavon_ast::{Attr, Block, Caption, Format, Inline, Pandoc};
use weavon_core::{CompatMode, Context, Writer, WriterOptions};
use weavon_testkit::format_tests::{
    assert_readers_stop, assert_writers_keep_the_output_limit, assert_writers_stop, paragraphs,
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

#[test]
fn a_reader_stops_at_the_deadline_and_at_the_cancel_token() {
    assert_readers_stop(weavon_xmlformats::reader, READERS);
}

#[test]
fn a_writer_stops_at_the_deadline_and_at_the_cancel_token() {
    assert_writers_stop(weavon_xmlformats::writer, WRITERS, &[paragraphs()]);
}

#[test]
fn a_writer_keeps_the_output_limit() {
    assert_writers_keep_the_output_limit(weavon_xmlformats::writer, WRITERS, &paragraphs());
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
