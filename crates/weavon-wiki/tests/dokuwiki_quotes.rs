//! Checks DokuWiki quotes against <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> and their reading time.

#![allow(
    clippy::panic,
    clippy::unwrap_used,
    reason = "a failed step stops the test with a panic"
)]

use std::time::{Duration, Instant};

use weavon_ast::{Block, Inline, Pandoc, json};
use weavon_core::{Context, Reader, ReaderOptions, Sources};

fn read(input: &str) -> Pandoc {
    let Some(Reader::Text(reader)) = weavon_wiki::reader("dokuwiki") else {
        panic!("missing wiki reader");
    };
    // The CLI reads with a nesting limit of 16 384.
    let mut context = Context::pure();
    context.limits.max_nesting_depth = 16_384;
    reader
        .read(
            &Sources::from_text(input),
            &ReaderOptions::default(),
            &mut context,
        )
        .unwrap()
}

fn plain(text: &str) -> Block {
    Block::Plain(vec![Inline::Str(text.into())])
}

fn quote(depth: usize, mut blocks: Vec<Block>) -> Block {
    for _ in 1..depth {
        blocks = vec![Block::BlockQuote(blocks)];
    }
    Block::BlockQuote(blocks)
}

fn elapsed(input: &str) -> Duration {
    let start = Instant::now();
    std::hint::black_box(read(input));
    start.elapsed()
}

fn assert_linear(small: &str, large: &str) {
    if std::env::var_os("WEAVON_TIMING").is_some() {
        let mut reference = Duration::MAX;
        let mut test = Duration::MAX;
        for _ in 0..3 {
            reference = reference.min(elapsed(small));
            test = test.min(elapsed(large));
        }
        assert!(
            test < reference * 9 + Duration::from_millis(150),
            "{reference:?} and {test:?}"
        );
    }
}

fn on_large_stack(test: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(test)
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn nested_quotes_read_in_time_linear_in_the_depth() {
    on_large_stack(|| {
        let nested = |depth: usize| format!("{} x", ">".repeat(depth));
        assert_eq!(
            read(&nested(1_000)).blocks,
            [quote(1_000, vec![plain("x")])]
        );
        assert_linear(&nested(1_000), &nested(4_000));
    });
}

#[test]
fn quotes_with_a_shared_prefix_read_in_time_linear_in_the_depth() {
    on_large_stack(|| {
        let shared = |depth: usize| format!("{} x\n> y", ">".repeat(depth));
        assert_eq!(
            read(&shared(1_000)).blocks,
            [Block::BlockQuote(vec![
                quote(999, vec![plain("x")]),
                plain("y")
            ])]
        );
        assert_linear(&shared(1_000), &shared(4_000));
    });
}

const PANDOC_QUOTES: &[(&str, &str)] = &[
    (
        "> > > x",
        r##"{"pandoc-api-version":[1,23,1,2],"meta":{},"blocks":[{"t":"BlockQuote","c":[{"t":"Plain","c":[{"t":"Str","c":">"},{"t":"Space"},{"t":"Str","c":">"},{"t":"Space"},{"t":"Str","c":"x"}]}]}]}"##,
    ),
    (
        "> ",
        r##"{"pandoc-api-version":[1,23,1,2],"meta":{},"blocks":[{"t":"Para","c":[{"t":"Str","c":">"}]}]}"##,
    ),
    (
        ">",
        r##"{"pandoc-api-version":[1,23,1,2],"meta":{},"blocks":[{"t":"Para","c":[{"t":"Str","c":">"}]}]}"##,
    ),
    (
        ">> a\n>>\n>> b",
        r##"{"pandoc-api-version":[1,23,1,2],"meta":{},"blocks":[{"t":"BlockQuote","c":[{"t":"BlockQuote","c":[{"t":"Plain","c":[{"t":"Str","c":"a"}]}]}]},{"t":"Para","c":[{"t":"Str","c":">>"}]},{"t":"BlockQuote","c":[{"t":"BlockQuote","c":[{"t":"Plain","c":[{"t":"Str","c":"b"}]}]}]}]}"##,
    ),
    (
        "> a\n>\n> b",
        r##"{"pandoc-api-version":[1,23,1,2],"meta":{},"blocks":[{"t":"BlockQuote","c":[{"t":"Plain","c":[{"t":"Str","c":"a"}]}]},{"t":"Para","c":[{"t":"Str","c":">"}]},{"t":"BlockQuote","c":[{"t":"Plain","c":[{"t":"Str","c":"b"}]}]}]}"##,
    ),
    (
        "x\n>",
        r##"{"pandoc-api-version":[1,23,1,2],"meta":{},"blocks":[{"t":"Para","c":[{"t":"Str","c":"x"},{"t":"SoftBreak"},{"t":"Str","c":">"}]}]}"##,
    ),
    (
        ">>>\n>> a",
        r##"{"pandoc-api-version":[1,23,1,2],"meta":{},"blocks":[{"t":"Para","c":[{"t":"Str","c":">>>"}]},{"t":"BlockQuote","c":[{"t":"BlockQuote","c":[{"t":"Plain","c":[{"t":"Str","c":"a"}]}]}]}]}"##,
    ),
    (
        "> ====== H ======",
        r##"{"pandoc-api-version":[1,23,1,2],"meta":{},"blocks":[{"t":"BlockQuote","c":[{"t":"Plain","c":[{"t":"Str","c":"======"},{"t":"Space"},{"t":"Str","c":"H"},{"t":"Space"},{"t":"Str","c":"======"}]}]}]}"##,
    ),
    (
        "> ====== H ======\n> b",
        r##"{"pandoc-api-version":[1,23,1,2],"meta":{},"blocks":[{"t":"BlockQuote","c":[{"t":"Plain","c":[{"t":"Str","c":"======"},{"t":"Space"},{"t":"Str","c":"H"},{"t":"Space"},{"t":"Str","c":"======"},{"t":"LineBreak"},{"t":"Str","c":"b"}]}]}]}"##,
    ),
    (
        "> * a",
        r##"{"pandoc-api-version":[1,23,1,2],"meta":{},"blocks":[{"t":"BlockQuote","c":[{"t":"Plain","c":[{"t":"Str","c":"*"},{"t":"Space"},{"t":"Str","c":"a"}]}]}]}"##,
    ),
    (
        "> | a |",
        r##"{"pandoc-api-version":[1,23,1,2],"meta":{},"blocks":[{"t":"BlockQuote","c":[{"t":"Plain","c":[{"t":"Str","c":"|"},{"t":"Space"},{"t":"Str","c":"a"},{"t":"Space"},{"t":"Str","c":"|"}]}]}]}"##,
    ),
    (
        "> **a\n> b**",
        r##"{"pandoc-api-version":[1,23,1,2],"meta":{},"blocks":[{"t":"BlockQuote","c":[{"t":"Plain","c":[{"t":"Strong","c":[{"t":"Str","c":"a"},{"t":"SoftBreak"},{"t":"Str","c":">"},{"t":"Space"},{"t":"Str","c":"b"}]}]}]}]}"##,
    ),
    (
        ">>a **b\n>>c** d",
        r##"{"pandoc-api-version":[1,23,1,2],"meta":{},"blocks":[{"t":"BlockQuote","c":[{"t":"BlockQuote","c":[{"t":"Plain","c":[{"t":"Str","c":"a"},{"t":"Space"},{"t":"Strong","c":[{"t":"Str","c":"b"},{"t":"SoftBreak"},{"t":"Str","c":">>c"}]},{"t":"Space"},{"t":"Str","c":"d"}]}]}]}]}"##,
    ),
    (
        "> //a\n> b// c\n>> d",
        r##"{"pandoc-api-version":[1,23,1,2],"meta":{},"blocks":[{"t":"BlockQuote","c":[{"t":"Plain","c":[{"t":"Emph","c":[{"t":"Str","c":"a"},{"t":"SoftBreak"},{"t":"Str","c":">"},{"t":"Space"},{"t":"Str","c":"b"}]},{"t":"Space"},{"t":"Str","c":"c"}]},{"t":"BlockQuote","c":[{"t":"Plain","c":[{"t":"Str","c":"d"}]}]}]}]}"##,
    ),
    (
        "> **a\nb**",
        r##"{"pandoc-api-version":[1,23,1,2],"meta":{},"blocks":[{"t":"BlockQuote","c":[{"t":"Plain","c":[{"t":"Strong","c":[{"t":"Str","c":"a"},{"t":"SoftBreak"},{"t":"Str","c":"b"}]}]}]}]}"##,
    ),
    (
        "> **a\n\nb**",
        r##"{"pandoc-api-version":[1,23,1,2],"meta":{},"blocks":[{"t":"BlockQuote","c":[{"t":"Plain","c":[{"t":"Str","c":"**a"}]}]},{"t":"Para","c":[{"t":"Str","c":"b**"}]}]}"##,
    ),
    (
        "> <nowiki>a\n> b</nowiki>",
        r##"{"pandoc-api-version":[1,23,1,2],"meta":{},"blocks":[{"t":"BlockQuote","c":[{"t":"Plain","c":[{"t":"Str","c":"a"},{"t":"SoftBreak"},{"t":"Str","c":">"},{"t":"Space"},{"t":"Str","c":"b"}]}]}]}"##,
    ),
    (
        "> ((note\n> x))",
        r##"{"pandoc-api-version":[1,23,1,2],"meta":{},"blocks":[{"t":"BlockQuote","c":[{"t":"Plain","c":[{"t":"Note","c":[{"t":"Para","c":[{"t":"Str","c":"note"},{"t":"SoftBreak"},{"t":"Str","c":">"},{"t":"Space"},{"t":"Str","c":"x"}]}]}]}]}]}"##,
    ),
    (
        "> [[a|b\n> c]]",
        r##"{"pandoc-api-version":[1,23,1,2],"meta":{},"blocks":[{"t":"BlockQuote","c":[{"t":"Plain","c":[{"t":"Link","c":[["",[],[]],[{"t":"Str","c":"b"},{"t":"SoftBreak"},{"t":"Str","c":">"},{"t":"Space"},{"t":"Str","c":"c"}],["a",""]]}]}]}]}"##,
    ),
    (
        "> <del>a\n> b</del>",
        r##"{"pandoc-api-version":[1,23,1,2],"meta":{},"blocks":[{"t":"BlockQuote","c":[{"t":"Plain","c":[{"t":"Strikeout","c":[{"t":"Str","c":"a"},{"t":"SoftBreak"},{"t":"Str","c":">"},{"t":"Space"},{"t":"Str","c":"b"}]}]}]}]}"##,
    ),
    (
        ">\t> x",
        r##"{"pandoc-api-version":[1,23,1,2],"meta":{},"blocks":[{"t":"BlockQuote","c":[{"t":"Plain","c":[{"t":"Str","c":">"},{"t":"Space"},{"t":"Str","c":"x"}]}]}]}"##,
    ),
    (
        "> <code>x</code>\n> b",
        r##"{"pandoc-api-version":[1,23,1,2],"meta":{},"blocks":[{"t":"BlockQuote","c":[{"t":"CodeBlock","c":[["",[],[]],"x"]},{"t":"Plain","c":[{"t":"Str","c":"b"}]}]}]}"##,
    ),
    (
        "> a\n> <code>x</code>\n> b",
        r##"{"pandoc-api-version":[1,23,1,2],"meta":{},"blocks":[{"t":"BlockQuote","c":[{"t":"CodeBlock","c":[["",[],[]],"x"]},{"t":"Plain","c":[{"t":"Str","c":"b"}]}]}]}"##,
    ),
    (
        "> <code>x</code> y\n> z",
        r##"{"pandoc-api-version":[1,23,1,2],"meta":{},"blocks":[{"t":"BlockQuote","c":[{"t":"CodeBlock","c":[["",[],[]],"x"]}]},{"t":"Para","c":[{"t":"Str","c":"y"}]},{"t":"BlockQuote","c":[{"t":"Plain","c":[{"t":"Str","c":"z"}]}]}]}"##,
    ),
    (
        "> a <code>x</code> b",
        r##"{"pandoc-api-version":[1,23,1,2],"meta":{},"blocks":[{"t":"Para","c":[{"t":"Str","c":">"},{"t":"Space"},{"t":"Str","c":"a"}]},{"t":"CodeBlock","c":[["",[],[]],"x"]},{"t":"Para","c":[{"t":"Str","c":"b"}]}]}"##,
    ),
    (
        "> a\n>> b\n> c",
        r##"{"pandoc-api-version":[1,23,1,2],"meta":{},"blocks":[{"t":"BlockQuote","c":[{"t":"Plain","c":[{"t":"Str","c":"a"}]},{"t":"BlockQuote","c":[{"t":"Plain","c":[{"t":"Str","c":"b"}]}]},{"t":"Plain","c":[{"t":"Str","c":"c"}]}]}]}"##,
    ),
    (
        ">>> a\n>> b\n> c",
        r##"{"pandoc-api-version":[1,23,1,2],"meta":{},"blocks":[{"t":"BlockQuote","c":[{"t":"BlockQuote","c":[{"t":"BlockQuote","c":[{"t":"Plain","c":[{"t":"Str","c":"a"}]}]},{"t":"Plain","c":[{"t":"Str","c":"b"}]}]},{"t":"Plain","c":[{"t":"Str","c":"c"}]}]}]}"##,
    ),
    (
        "> a\n>> b\n>>> c",
        r##"{"pandoc-api-version":[1,23,1,2],"meta":{},"blocks":[{"t":"BlockQuote","c":[{"t":"Plain","c":[{"t":"Str","c":"a"}]},{"t":"BlockQuote","c":[{"t":"Plain","c":[{"t":"Str","c":"b"}]},{"t":"BlockQuote","c":[{"t":"Plain","c":[{"t":"Str","c":"c"}]}]}]}]}]}"##,
    ),
    (
        ">> a\n> b\n>> c",
        r##"{"pandoc-api-version":[1,23,1,2],"meta":{},"blocks":[{"t":"BlockQuote","c":[{"t":"BlockQuote","c":[{"t":"Plain","c":[{"t":"Str","c":"a"}]}]},{"t":"Plain","c":[{"t":"Str","c":"b"}]},{"t":"BlockQuote","c":[{"t":"Plain","c":[{"t":"Str","c":"c"}]}]}]}]}"##,
    ),
    (
        "> a\nb",
        r##"{"pandoc-api-version":[1,23,1,2],"meta":{},"blocks":[{"t":"BlockQuote","c":[{"t":"Plain","c":[{"t":"Str","c":"a"}]}]},{"t":"Para","c":[{"t":"Str","c":"b"}]}]}"##,
    ),
    (
        "> a  \n> b",
        r##"{"pandoc-api-version":[1,23,1,2],"meta":{},"blocks":[{"t":"BlockQuote","c":[{"t":"Plain","c":[{"t":"Str","c":"a"},{"t":"LineBreak"},{"t":"Str","c":"b"}]}]}]}"##,
    ),
    (
        "> a \\\\ \n> b",
        r##"{"pandoc-api-version":[1,23,1,2],"meta":{},"blocks":[{"t":"BlockQuote","c":[{"t":"Plain","c":[{"t":"Str","c":"a"},{"t":"LineBreak"},{"t":"LineBreak"},{"t":"Str","c":"b"}]}]}]}"##,
    ),
    (
        ">> a\\\\ \n>>> b",
        r##"{"pandoc-api-version":[1,23,1,2],"meta":{},"blocks":[{"t":"BlockQuote","c":[{"t":"BlockQuote","c":[{"t":"Plain","c":[{"t":"Str","c":"a"},{"t":"LineBreak"}]},{"t":"BlockQuote","c":[{"t":"Plain","c":[{"t":"Str","c":"b"}]}]}]}]}]}"##,
    ),
    (
        "> a \\\\ \n  b",
        r##"{"pandoc-api-version":[1,23,1,2],"meta":{},"blocks":[{"t":"BlockQuote","c":[{"t":"Plain","c":[{"t":"Str","c":"a"},{"t":"LineBreak"}]}]},{"t":"CodeBlock","c":[["",[],[]],"b\n"]}]}"##,
    ),
    (
        "> a \\\\\n  b",
        r##"{"pandoc-api-version":[1,23,1,2],"meta":{},"blocks":[{"t":"BlockQuote","c":[{"t":"Plain","c":[{"t":"Str","c":"a"},{"t":"LineBreak"},{"t":"Str","c":"b"}]}]}]}"##,
    ),
    (
        "> a **b\n  \n> c**",
        r##"{"pandoc-api-version":[1,23,1,2],"meta":{},"blocks":[{"t":"BlockQuote","c":[{"t":"Plain","c":[{"t":"Str","c":"a"},{"t":"Space"},{"t":"Strong","c":[{"t":"Str","c":"b"},{"t":"SoftBreak"},{"t":"Str","c":">"},{"t":"Space"},{"t":"Str","c":"c"}]}]}]}]}"##,
    ),
    (
        "> a **b\n\n> c**",
        r##"{"pandoc-api-version":[1,23,1,2],"meta":{},"blocks":[{"t":"BlockQuote","c":[{"t":"Plain","c":[{"t":"Str","c":"a"},{"t":"Space"},{"t":"Str","c":"**b"}]}]},{"t":"BlockQuote","c":[{"t":"Plain","c":[{"t":"Str","c":"c**"}]}]}]}"##,
    ),
    (
        "> a**b\n> **c",
        r##"{"pandoc-api-version":[1,23,1,2],"meta":{},"blocks":[{"t":"BlockQuote","c":[{"t":"Plain","c":[{"t":"Str","c":"a**b"},{"t":"LineBreak"},{"t":"Str","c":"**c"}]}]}]}"##,
    ),
    (
        ">//\n  //",
        r##"{"pandoc-api-version":[1,23,1,2],"meta":{},"blocks":[{"t":"BlockQuote","c":[{"t":"Plain","c":[{"t":"Str","c":"//"}]}]},{"t":"CodeBlock","c":[["",[],[]],"//\n"]}]}"##,
    ),
    (
        "> a <html>x\n\ny</html>",
        r##"{"pandoc-api-version":[1,23,1,2],"meta":{},"blocks":[{"t":"BlockQuote","c":[{"t":"Plain","c":[{"t":"Str","c":"a"},{"t":"Space"},{"t":"RawInline","c":["html","x\n\ny"]}]}]}]}"##,
    ),
    (
        "> a [[x\n\ny]]",
        r##"{"pandoc-api-version":[1,23,1,2],"meta":{},"blocks":[{"t":"BlockQuote","c":[{"t":"Plain","c":[{"t":"Str","c":"a"},{"t":"Space"},{"t":"Link","c":[["",[],[]],[{"t":"Str","c":"x\n\ny"}],["x\n\ny",""]]}]}]}]}"##,
    ),
    (
        "> a ((x\n  \ny))",
        r##"{"pandoc-api-version":[1,23,1,2],"meta":{},"blocks":[{"t":"BlockQuote","c":[{"t":"Plain","c":[{"t":"Str","c":"a"},{"t":"Space"},{"t":"Note","c":[{"t":"Para","c":[{"t":"Str","c":"x"},{"t":"SoftBreak"},{"t":"Str","c":"y"}]}]}]}]}]}"##,
    ),
    (
        "> a ((x\n\ny))",
        r##"{"pandoc-api-version":[1,23,1,2],"meta":{},"blocks":[{"t":"BlockQuote","c":[{"t":"Plain","c":[{"t":"Str","c":"a"},{"t":"Space"},{"t":"Str","c":"((x"}]}]},{"t":"Para","c":[{"t":"Str","c":"y))"}]}]}"##,
    ),
];

#[test]
fn quotes_between_paragraph_lines_read_in_time_linear_in_the_count() {
    let alternate = |count: usize| "> a **x\nb //\n".repeat(count);
    let pair = [
        Block::BlockQuote(vec![Block::Plain(vec![
            Inline::Str("a".into()),
            Inline::Space,
            Inline::Str("**x".into()),
        ])]),
        Block::Para(vec![
            Inline::Str("b".into()),
            Inline::Space,
            Inline::Str("//".into()),
        ]),
    ];
    assert_eq!(
        read(&alternate(1_000)).blocks,
        pair.iter().cycle().take(2_000).cloned().collect::<Vec<_>>()
    );
    assert_linear(&alternate(1_000), &alternate(4_000));
}

#[test]
fn quotes_read_like_pandoc() {
    let wrong: Vec<&str> = PANDOC_QUOTES
        .iter()
        .filter(|(input, expected)| {
            json::to_json(&read(input)) != json::to_json(&json::from_json(expected).unwrap())
        })
        .map(|(input, _)| *input)
        .collect();
    assert!(wrong.is_empty(), "{wrong:#?}");
}
