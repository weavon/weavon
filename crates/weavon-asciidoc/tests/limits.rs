//! The deadline, the cancel token and the output limit of a conversion.

use std::time::Instant;
use weavon_ast::{Block, Inline, Pandoc};
use weavon_core::{
    CancelToken, Context, Error, Reader, ReaderOptions, Sources, Writer, WriterOptions,
    default_extensions,
};

const READERS: &[(&str, &str)] = &[("asciidoc", "text\n")];
const WRITERS: &[&str] = &["asciidoc", "asciidoctor", "asciidoc_legacy"];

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
        let Some(Reader::Text(reader)) = weavon_asciidoc::reader(format) else {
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
        let Some(Writer::Text(writer)) = weavon_asciidoc::writer(format) else {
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
        let Some(Writer::Text(writer)) = weavon_asciidoc::writer(format) else {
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

#[test]
fn macro_colon_scan_scales_linearly_and_meets_deadline() {
    use std::time::Duration;

    let Some(Reader::Text(reader)) = weavon_asciidoc::reader("asciidoc") else {
        unreachable!("no text reader for asciidoc");
    };
    let mut options = ReaderOptions::default();
    options.extensions = default_extensions("asciidoc");

    let huge = "kbd:".repeat(100_000);
    let parsed = reader.read(&Sources::from_text(&huge), &options, &mut Context::pure());
    assert!(parsed.is_ok(), "400 KB macro scan failed: {parsed:?}");

    if std::env::var_os("WEAVON_TIMING").is_some() {
        let mut context = Context::pure();
        let deadline_start = Instant::now();
        context.set_deadline(Some(deadline_start + Duration::from_secs(1)));
        let deadline_parsed = reader.read(&Sources::from_text(&huge), &options, &mut context);
        let deadline_elapsed = deadline_start.elapsed();
        assert!(
            deadline_parsed.is_ok() && deadline_elapsed < Duration::from_secs(1),
            "400 KB macro scan missed 1s deadline ({deadline_elapsed:?}): {deadline_parsed:?}"
        );

        for (label, unit, small_n) in [
            ("kbd:", "kbd:", 12_500usize),
            ("https://é/", "https://é/", 5_000usize),
        ] {
            let small = unit.repeat(small_n);
            let large = unit.repeat(small_n * 4);
            let mut small_best = Duration::MAX;
            let mut large_best = Duration::MAX;
            let mut all_ok = true;
            for _ in 0..3 {
                let start = Instant::now();
                all_ok &= std::hint::black_box(
                    reader
                        .read(&Sources::from_text(&small), &options, &mut Context::pure())
                        .is_ok(),
                );
                small_best = small_best.min(start.elapsed());

                let start = Instant::now();
                all_ok &= std::hint::black_box(
                    reader
                        .read(&Sources::from_text(&large), &options, &mut Context::pure())
                        .is_ok(),
                );
                large_best = large_best.min(start.elapsed());
            }
            assert!(
                all_ok && large_best < small_best * 9 + Duration::from_millis(150),
                "asciidoc {label}: ok={all_ok}, {small_best:?} vs {large_best:?}"
            );
        }
    }
}
