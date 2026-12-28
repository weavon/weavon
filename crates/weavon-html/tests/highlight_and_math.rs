//! Checks highlighted blocks and TeX fallback warnings against <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->.
#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "a failed step stops the test with a panic"
)]

use std::path::Path;

use serde_json::Value;
use weavon_core::{Context, FormatSpec, Output, WriterOptions};

fn oracle(suite: &str) -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../conformance/expected")
        .join(format!("{suite}.json"));
    let data = std::fs::read_to_string(path).unwrap();
    serde_json::from_str(&data).unwrap()
}

fn check_write(oracle: &Value, case: &str, format: &str) {
    let units = &oracle["units"];
    let input = units[format!("{case}#read")]["stdout"].as_str().unwrap();
    let expected = &units[format!("{case}#write:{format}")];
    let doc = weavon_ast::json::from_json(input).unwrap();
    let mut options = WriterOptions::default();
    options.extensions = FormatSpec::parse(format).extensions().unwrap();
    let mut context = Context::pure();
    let writer = weavon_html::writer(format).unwrap();
    let Output::Text(text) = writer.write(&doc, &options, &mut context).unwrap() else {
        panic!("the HTML writer gives text");
    };
    assert_eq!(
        format!("{text}\n"),
        expected["stdout"].as_str().unwrap(),
        "{case} in {format}"
    );
    let warnings: String = context
        .log()
        .iter()
        .map(|message| message.render())
        .collect();
    assert_eq!(
        warnings,
        expected["stderr"].as_str().unwrap(),
        "{case} in {format}"
    );
}

#[test]
fn m4_blocks_match_the_oracle() {
    let oracle = oracle("highlight/blocks-2");
    for index in 0..5 {
        check_write(&oracle, &format!("m4-{index}"), "html");
    }
}

#[test]
fn tex_fallback_warning_matches_the_oracle() {
    let oracle = oracle("html-writer/cite-math");
    for format in ["html", "html4"] {
        check_write(&oracle, "math-special-chars", format);
    }
}

#[test]
fn buffered_code_block_in_list_item_wraps_start_tag_at_column_limit() {
    use weavon_ast::{Attr, Block, Pandoc, Text};
    use weavon_core::WrapOption;

    let code_block = Block::code_block(
        Attr {
            id: Text::default(),
            classes: vec![Text::new("some-lang")],
            attributes: Vec::new(),
        },
        Text::new("hi"),
    );
    let mut options = WriterOptions::default();
    options.extensions = FormatSpec::parse("html5").extensions().unwrap();
    options.wrap_text = WrapOption::WrapAuto;
    options.columns = 32;
    let writer = weavon_html::writer("html5").unwrap();

    // Inside <li>, "<li>" adds 4 columns so "<pre class=\"some-lang\"><code>" exceeds 32.
    let in_list = Pandoc {
        meta: Default::default(),
        blocks: vec![Block::BulletList(vec![vec![code_block.clone()]])],
    };
    let Output::Text(list_out) = writer
        .write(&in_list, &options, &mut Context::pure())
        .unwrap()
    else {
        panic!("the HTML writer gives text");
    };
    assert_eq!(
        list_out,
        "<ul>\n<li><pre\nclass=\"some-lang\"><code>hi</code></pre></li>\n</ul>"
    );

    // At column 0, "<pre class=\"some-lang\"><code>" (29 cols) fits within 32.
    let top_level = Pandoc {
        meta: Default::default(),
        blocks: vec![code_block],
    };
    let Output::Text(top_out) = writer
        .write(&top_level, &options, &mut Context::pure())
        .unwrap()
    else {
        panic!("the HTML writer gives text");
    };
    assert_eq!(top_out, "<pre class=\"some-lang\"><code>hi</code></pre>");
}

#[test]
fn buffered_nested_ordered_list_in_list_item_wraps_start_tag_at_column_limit() {
    use weavon_ast::{
        Block, Inline, ListAttributes, ListNumberDelim, ListNumberStyle, Pandoc, Text,
    };
    use weavon_core::WrapOption;

    let nested_ol = Block::ordered_list(
        ListAttributes {
            start: 1,
            style: ListNumberStyle::Decimal,
            delim: ListNumberDelim::Period,
        },
        vec![vec![Block::Plain(vec![Inline::Str(Text::new("a"))])]],
    );
    let mut options = WriterOptions::default();
    options.extensions = FormatSpec::parse("html5").extensions().unwrap();
    options.wrap_text = WrapOption::WrapAuto;
    options.columns = 13;
    let writer = weavon_html::writer("html5").unwrap();

    // Inside <li>, "<li>" (4) + "<ol type=\"1\">" (13) = 17 > 13, so wrap before type.
    let in_list = Pandoc {
        meta: Default::default(),
        blocks: vec![Block::BulletList(vec![vec![nested_ol.clone()]])],
    };
    let Output::Text(list_out) = writer
        .write(&in_list, &options, &mut Context::pure())
        .unwrap()
    else {
        panic!("the HTML writer gives text");
    };
    assert_eq!(
        list_out,
        "<ul>\n<li><ol\ntype=\"1\">\n<li>a</li>\n</ol></li>\n</ul>"
    );

    // At column 0, "<ol type=\"1\">" (13 cols) fits within 13.
    let top_level = Pandoc {
        meta: Default::default(),
        blocks: vec![nested_ol],
    };
    let Output::Text(top_out) = writer
        .write(&top_level, &options, &mut Context::pure())
        .unwrap()
    else {
        panic!("the HTML writer gives text");
    };
    assert_eq!(top_out, "<ol type=\"1\">\n<li>a</li>\n</ol>");
}
