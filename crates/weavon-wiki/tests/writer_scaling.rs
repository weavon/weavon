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

const DEPTH: usize = 4_500;

/// Puts blocks in a list with one item.
type List = fn(Vec<Block>) -> Block;

const LISTS: [(List, &str); 3] = [
    (|item| Block::BulletList(vec![item]), "bullets"),
    (
        |item| Block::ordered_list(ListAttributes::default(), vec![item]),
        "numbers",
    ),
    (
        |item| Block::DefinitionList(vec![(text("t"), vec![item])]),
        "definitions",
    ),
];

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

/// Writes `doc` on a thread with a large stack. Gives the output or the
/// error, and the shortest time of three runs.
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

/// Each line starts with the indent of its level, so the output has about
/// 20 million bytes.
#[test]
fn deep_dokuwiki_lists_are_fast() {
    for (list, kind) in LISTS {
        for last in [paragraph(), two_paragraphs()] {
            let blocks = last.len();
            let (output, time) = write("dokuwiki", nested(list, DEPTH, last), u64::MAX);
            assert!(output.is_ok(), "{kind} {blocks}: {output:?}");
            assert!(
                time < Duration::from_millis(1_500),
                "{kind} {blocks}: {time:?}"
            );
        }
    }
}

/// Two paragraphs make each list an HTML list, which has no indent.
#[test]
fn deep_mediawiki_html_lists_take_linear_time() {
    for (list, kind) in LISTS {
        let small = nested(list, DEPTH / 4, two_paragraphs());
        let (_, small) = write("mediawiki", small, u64::MAX);
        let large = nested(list, DEPTH, two_paragraphs());
        let (output, large) = write("mediawiki", large, u64::MAX);
        assert!(output.is_ok(), "{kind}: {output:?}");
        assert!(
            large < small * 8 + Duration::from_millis(50),
            "{kind}: {small:?} and {large:?}"
        );
    }
}

#[test]
fn a_deep_dokuwiki_list_stops_at_the_size_limit() {
    for (list, kind) in LISTS {
        let doc = nested(list, DEPTH, two_paragraphs());
        let (output, time) = write("dokuwiki", doc, 100_000);
        assert_eq!(
            output.err().as_deref(),
            Some("Wiki output size limit exceeded"),
            "{kind}"
        );
        assert!(time < Duration::from_millis(500), "{kind}: {time:?}");
    }
}

#[test]
fn one_long_item_in_a_dokuwiki_list_stops_at_the_size_limit() {
    let words = vec![Block::Plain(text("word")); 1_000];
    for (list, kind) in LISTS {
        let doc = nested(list, 0, words.clone());
        let (output, _) = write("dokuwiki", doc, 2_000);
        assert_eq!(
            output.err().as_deref(),
            Some("Wiki output size limit exceeded"),
            "{kind}"
        );
    }
}
