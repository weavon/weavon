//! Checks how the MediaWiki writer writes a div or a header inside an HTML
//! list item or definition.

use weavon_ast::{Attr, Block, Inline, Meta, Pandoc};
use weavon_core::{Context, Output, WriterOptions};

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

fn write(blocks: Vec<Block>) -> TestResult<String> {
    let doc = Pandoc {
        meta: Meta::default(),
        blocks,
    };
    let writer = weavon_wiki::writer("mediawiki").ok_or("Missing writer.")?;
    let Output::Text(mut text) =
        writer.write(&doc, &WriterOptions::default(), &mut Context::pure())?
    else {
        return Err("Expected text output.".into());
    };
    if !text.ends_with('\n') {
        text.push('\n');
    }
    Ok(text.to_string())
}

fn s(text: &str) -> Inline {
    Inline::Str(text.into())
}

fn para(text: &str) -> Block {
    Block::Para(vec![s(text)])
}

fn plain(text: &str) -> Block {
    Block::Plain(vec![s(text)])
}

fn div(blocks: Vec<Block>) -> Block {
    Block::Div(Box::new((Attr::default(), blocks)))
}

fn item(blocks: Vec<Block>) -> Block {
    Block::BulletList(vec![blocks])
}

#[test]
fn mediawiki_writer_writes_div_content_in_an_item_as_html_like_pandoc() -> TestResult {
    let attr = Attr {
        id: "i".into(),
        classes: vec!["c".into()],
        attributes: Vec::new(),
    };
    let cases = [
        (
            item(vec![div(vec![para("a")])]),
            "<ul>\n<li><div>\n<p>a</p>\n</div></li></ul>\n",
        ),
        (
            item(vec![div(vec![para("a"), para("b")])]),
            "<ul>\n<li><div>\n<p>a</p>\n<p>b</p>\n</div></li></ul>\n",
        ),
        (
            item(vec![div(vec![item(vec![plain("a")])])]),
            "<ul>\n<li><div>\n<ul>\n<li>a</li></ul>\n\n</div></li></ul>\n",
        ),
        (
            item(vec![div(vec![Block::HorizontalRule])]),
            "<ul>\n<li><div>\n\n-----\n\n</div></li></ul>\n",
        ),
        (
            item(vec![div(vec![div(vec![para("a")])])]),
            "<ul>\n<li><div>\n<div>\n<p>a</p>\n</div>\n\n</div></li></ul>\n",
        ),
        (
            item(vec![Block::Div(Box::new((attr, vec![para("a")])))]),
            "<ul>\n<li><div id=\"i\" class=\"c\">\n<p>a</p>\n</div></li></ul>\n",
        ),
        (
            Block::DefinitionList(vec![(vec![s("t")], vec![vec![div(vec![para("a")])]])]),
            "<dl>\n<dt>t</dt>\n<dd><div>\n<p>a</p>\n</div></dd></dl>\n",
        ),
        (
            item(vec![div(vec![plain("a")]), plain("c")]),
            "<ul>\n<li><div>\na\n</div>\n\nc</li></ul>\n",
        ),
        (
            item(vec![div(Vec::new()), plain("c")]),
            "<ul>\n<li><div>\n</div>\n\nc</li></ul>\n",
        ),
    ];
    for (block, expected) in cases {
        assert_eq!(write(vec![block])?, expected);
    }
    Ok(())
}

#[test]
fn mediawiki_writer_leaves_an_empty_line_after_a_header_in_an_item_like_pandoc() -> TestResult {
    let header = Block::header(2, Attr::default(), vec![s("h")]);
    assert_eq!(
        write(vec![item(vec![header, plain("c")])])?,
        "<ul>\n<li>== h ==\n\nc</li></ul>\n"
    );
    Ok(())
}
