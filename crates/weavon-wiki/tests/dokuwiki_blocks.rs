//! Checks DokuWiki code tags inside a paragraph, marks next to spaces, and footnote
//! text against <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->.

#![allow(
    clippy::panic,
    clippy::unwrap_used,
    reason = "a failed step stops the test with a panic"
)]

use weavon_ast::json;
use weavon_core::{Context, Reader, ReaderOptions, Sources};

const PANDOC_BLOCKS: &[(&str, &str)] = &[
    (
        "a <code>x</code> b",
        r##"{"pandoc-api-version":[1,23,1,2],"meta":{},"blocks":[{"t":"Para","c":[{"t":"Str","c":"a"}]},{"t":"CodeBlock","c":[["",[],[]],"x"]},{"t":"Para","c":[{"t":"Str","c":"b"}]}]}"##,
    ),
    (
        "a <file>x</file> b",
        r##"{"pandoc-api-version":[1,23,1,2],"meta":{},"blocks":[{"t":"Para","c":[{"t":"Str","c":"a"}]},{"t":"CodeBlock","c":[["",[],[]],"x"]},{"t":"Para","c":[{"t":"Str","c":"b"}]}]}"##,
    ),
    (
        "a <code>x b",
        r##"{"pandoc-api-version":[1,23,1,2],"meta":{},"blocks":[{"t":"Para","c":[{"t":"Str","c":"a"},{"t":"Space"},{"t":"Str","c":"<code>x"},{"t":"Space"},{"t":"Str","c":"b"}]}]}"##,
    ),
    (
        "x ((a\n> b)) z",
        r##"{"pandoc-api-version":[1,23,1,2],"meta":{},"blocks":[{"t":"Para","c":[{"t":"Str","c":"x"},{"t":"Space"},{"t":"Note","c":[{"t":"Para","c":[{"t":"Str","c":"a"},{"t":"SoftBreak"},{"t":"Str","c":">"},{"t":"Space"},{"t":"Str","c":"b"}]}]},{"t":"Space"},{"t":"Str","c":"z"}]}]}"##,
    ),
    (
        "x ((a\n  * b)) z",
        r##"{"pandoc-api-version":[1,23,1,2],"meta":{},"blocks":[{"t":"Para","c":[{"t":"Str","c":"x"},{"t":"Space"},{"t":"Note","c":[{"t":"Para","c":[{"t":"Str","c":"a"},{"t":"SoftBreak"},{"t":"Str","c":"*"},{"t":"Space"},{"t":"Str","c":"b"}]}]},{"t":"Space"},{"t":"Str","c":"z"}]}]}"##,
    ),
    (
        "x ((> b)) z",
        r##"{"pandoc-api-version":[1,23,1,2],"meta":{},"blocks":[{"t":"Para","c":[{"t":"Str","c":"x"},{"t":"Space"},{"t":"Note","c":[{"t":"Para","c":[{"t":"Str","c":">"},{"t":"Space"},{"t":"Str","c":"b"}]}]},{"t":"Space"},{"t":"Str","c":"z"}]}]}"##,
    ),
    (
        "x ((**a** b\n c)) z",
        r##"{"pandoc-api-version":[1,23,1,2],"meta":{},"blocks":[{"t":"Para","c":[{"t":"Str","c":"x"},{"t":"Space"},{"t":"Note","c":[{"t":"Para","c":[{"t":"Strong","c":[{"t":"Str","c":"a"}]},{"t":"Space"},{"t":"Str","c":"b"},{"t":"SoftBreak"},{"t":"Str","c":"c"}]}]},{"t":"Space"},{"t":"Str","c":"z"}]}]}"##,
    ),
    (
        "x ((a\\\\ b)) z",
        r##"{"pandoc-api-version":[1,23,1,2],"meta":{},"blocks":[{"t":"Para","c":[{"t":"Str","c":"x"},{"t":"Space"},{"t":"Note","c":[{"t":"Para","c":[{"t":"Str","c":"a"},{"t":"LineBreak"},{"t":"Str","c":"b"}]}]},{"t":"Space"},{"t":"Str","c":"z"}]}]}"##,
    ),
    (
        "a**b **c",
        r##"{"pandoc-api-version":[1,23,1,2],"meta":{},"blocks":[{"t":"Para","c":[{"t":"Str","c":"a**b"},{"t":"Space"},{"t":"Str","c":"**c"}]}]}"##,
    ),
    (
        "a//b //",
        r##"{"pandoc-api-version":[1,23,1,2],"meta":{},"blocks":[{"t":"Para","c":[{"t":"Str","c":"a//b"},{"t":"Space"},{"t":"Str","c":"//"}]}]}"##,
    ),
    (
        "a__b __c",
        r##"{"pandoc-api-version":[1,23,1,2],"meta":{},"blocks":[{"t":"Para","c":[{"t":"Str","c":"a__b"},{"t":"Space"},{"t":"Str","c":"__c"}]}]}"##,
    ),
    (
        "a** b**",
        r##"{"pandoc-api-version":[1,23,1,2],"meta":{},"blocks":[{"t":"Para","c":[{"t":"Str","c":"a**"},{"t":"Space"},{"t":"Str","c":"b**"}]}]}"##,
    ),
    (
        "a**b ** c** d**",
        r##"{"pandoc-api-version":[1,23,1,2],"meta":{},"blocks":[{"t":"Para","c":[{"t":"Str","c":"a**b"},{"t":"Space"},{"t":"Str","c":"**"},{"t":"Space"},{"t":"Str","c":"c**"},{"t":"Space"},{"t":"Str","c":"d**"}]}]}"##,
    ),
    (
        "a**b **c** d**",
        r##"{"pandoc-api-version":[1,23,1,2],"meta":{},"blocks":[{"t":"Para","c":[{"t":"Str","c":"a**b"},{"t":"Space"},{"t":"Strong","c":[{"t":"Str","c":"c"}]},{"t":"Space"},{"t":"Str","c":"d**"}]}]}"##,
    ),
];

#[test]
fn paragraph_text_reads_like_pandoc() {
    let Some(Reader::Text(reader)) = weavon_wiki::reader("dokuwiki") else {
        panic!("missing wiki reader");
    };
    let wrong: Vec<&str> = PANDOC_BLOCKS
        .iter()
        .filter(|(input, expected)| {
            let doc = reader
                .read(
                    &Sources::from_text(*input),
                    &ReaderOptions::default(),
                    &mut Context::pure(),
                )
                .unwrap();
            json::to_json(&doc) != json::to_json(&json::from_json(expected).unwrap())
        })
        .map(|(input, _)| *input)
        .collect();
    assert!(wrong.is_empty(), "{wrong:#?}");
}
