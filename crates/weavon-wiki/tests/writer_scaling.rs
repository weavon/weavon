//! Checks the time and the size limit of the writers for lists that nest
//! deeply.

#![allow(
    clippy::panic,
    clippy::unwrap_used,
    reason = "a failed step stops the test with a panic"
)]

use std::time::{Duration, Instant};

use weavon_ast::{Block, Inline, ListAttributes, Pandoc};
use weavon_core::{Context, Writer, WriterOptions};

include!("../../weavon-native/tests/shared/table.rs");

const DEPTH: usize = 4_500;

const FORMATS: [&str; 5] = ["dokuwiki", "mediawiki", "jira", "xwiki", "zimwiki"];

type List = fn(Vec<Block>) -> Block;

const LISTS: [(List, &str); 3] = rows! {
    |item| Block::BulletList(vec![item]) => "bullets";
    |item| Block::ordered_list(ListAttributes::default(), vec![item]) => "numbers";
    |item| Block::DefinitionList(vec![(text("t"), vec![item])]) => "definitions";
};

fn text(word: &str) -> Vec<Inline> {
    vec![Inline::Str(word.into())]
}

fn nested(list: List, depth: usize, last: Vec<Block>) -> Pandoc {
    let list = (0..depth).fold(list(last), |inner, _| {
        list(vec![Block::Plain(text("x")), inner])
    });
    Pandoc {
        blocks: vec![list],
        ..Default::default()
    }
}

fn write(format: &'static str, doc: Pandoc, limit: u64) -> (Result<String, String>, Duration) {
    std::thread::Builder::new()
        .stack_size(1 << 30)
        .spawn(move || {
            let Some(Writer::Text(writer)) = weavon_wiki::writer(format) else {
                panic!("missing wiki writer");
            };
            let mut context = Context::pure();
            context.limits.max_nesting_depth = 40_000;
            context.limits.max_input_size = limit;
            let mut time = Duration::MAX;
            let mut output = Ok(String::new());
            for _ in 0..3 {
                let start = Instant::now();
                let result = writer.write(&doc, &WriterOptions::default(), &mut context);
                time = time.min(start.elapsed());
                output = result
                    .map(|text| text.to_string())
                    .map_err(|error| error.to_string());
            }
            (output, time)
        })
        .unwrap()
        .join()
        .unwrap()
}

fn paragraph() -> Vec<Block> {
    vec![Block::Plain(text("y"))]
}

fn two_paragraphs() -> Vec<Block> {
    vec![Block::Para(text("y")), Block::Para(text("z"))]
}

/// A line can repeat the markers of each outer level, so the output size is not
/// always linear in the depth.
#[test]
fn deep_lists_are_fast() {
    for format in FORMATS {
        for (list, kind) in LISTS {
            for last in [paragraph(), two_paragraphs()] {
                let blocks = last.len();
                let (output, time) = write(format, nested(list, DEPTH, last), u64::MAX);
                assert!(output.is_ok(), "{format} {kind} {blocks}: {output:?}");
                if std::env::var_os("WEAVON_TIMING").is_some() {
                    assert!(
                        time < Duration::from_millis(500),
                        "{format} {kind} {blocks}: {time:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn deep_lists_without_markers_take_linear_time() {
    for (format, list, last) in [
        ("mediawiki", 0, two_paragraphs()),
        ("mediawiki", 1, two_paragraphs()),
        ("mediawiki", 2, two_paragraphs()),
        ("xwiki", 2, paragraph()),
        ("zimwiki", 2, paragraph()),
    ] {
        let (list, kind) = LISTS[list];
        let (_, small) = write(format, nested(list, DEPTH / 4, last.clone()), u64::MAX);
        let (output, large) = write(format, nested(list, DEPTH, last), u64::MAX);
        assert!(output.is_ok(), "{format} {kind}: {output:?}");
        if std::env::var_os("WEAVON_TIMING").is_some() {
            assert!(
                large < small * 6 + Duration::from_millis(40),
                "{format} {kind}: {small:?} and {large:?}"
            );
        }
    }
}

#[test]
fn deep_lists_stop_at_the_size_limit() {
    for format in FORMATS {
        for (list, kind) in LISTS {
            let doc = nested(list, DEPTH, paragraph());
            let (output, time) = write(format, doc, 20_000);
            assert_eq!(
                output.err().as_deref(),
                Some("Wiki output size limit exceeded"),
                "{format} {kind}"
            );
            if std::env::var_os("WEAVON_TIMING").is_some() {
                assert!(
                    time < Duration::from_millis(100),
                    "{format} {kind}: {time:?}"
                );
            }
        }
    }
}

#[test]
fn one_long_item_stops_at_the_size_limit() {
    let words = vec![Block::Plain(text("word")); 1_000];
    for format in FORMATS {
        for (list, kind) in LISTS {
            let doc = nested(list, 0, words.clone());
            let (output, _) = write(format, doc, 2_000);
            assert_eq!(
                output.err().as_deref(),
                Some("Wiki output size limit exceeded"),
                "{format} {kind}"
            );
        }
    }
}
