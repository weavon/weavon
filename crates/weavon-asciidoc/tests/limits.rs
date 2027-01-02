//! The deadline, the cancel token and the output limit of a conversion.

use std::time::Instant;
use weavon_core::{Context, Reader, ReaderOptions, Sources, default_extensions};
use weavon_testkit::format_tests::{
    assert_readers_stop, assert_writers_keep_the_output_limit, assert_writers_stop, paragraphs,
};

const READERS: &[(&str, &str)] = &[("asciidoc", "text\n")];
const WRITERS: &[&str] = &["asciidoc", "asciidoctor", "asciidoc_legacy"];

#[test]
fn a_reader_stops_at_the_deadline_and_at_the_cancel_token() {
    assert_readers_stop(weavon_asciidoc::reader, READERS);
}

#[test]
fn a_writer_stops_at_the_deadline_and_at_the_cancel_token() {
    assert_writers_stop(weavon_asciidoc::writer, WRITERS, &[paragraphs()]);
}

#[test]
fn a_writer_keeps_the_output_limit() {
    assert_writers_keep_the_output_limit(weavon_asciidoc::writer, WRITERS, &paragraphs());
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
