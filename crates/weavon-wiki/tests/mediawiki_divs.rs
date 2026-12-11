//! Checks how the MediaWiki writer writes an empty div.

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

fn div(id: &str, classes: &[&str], blocks: Vec<Block>) -> Block {
    let classes = classes.iter().map(|class| (*class).into()).collect();
    Block::Div(Box::new((Attr::new(id, classes, vec![]), blocks)))
}

#[test]
fn mediawiki_writer_writes_no_line_inside_an_empty_div_like_pandoc() -> TestResult {
    let para = |text: &str| Block::Para(vec![Inline::Str(text.into())]);
    let cases = [
        (vec![div("", &[], vec![])], "<div>\n</div>\n"),
        (vec![div("i", &[], vec![])], "<div id=\"i\">\n</div>\n"),
        (vec![div("", &["c"], vec![])], "<div class=\"c\">\n</div>\n"),
        (
            vec![div("", &[], vec![div("", &[], vec![])])],
            "<div>\n<div>\n</div>\n\n</div>\n",
        ),
        (
            vec![para("a"), div("", &[], vec![]), para("b")],
            "a\n\n<div>\n</div>\n\nb\n",
        ),
        (
            vec![Block::BlockQuote(vec![div("", &[], vec![])])],
            "<blockquote><div>\n</div>\n</blockquote>\n",
        ),
        (vec![div("", &[], vec![para("a")])], "<div>\na\n\n</div>\n"),
        (
            vec![div(
                "",
                &[],
                vec![Block::Plain(vec![Inline::Str("a".into())])],
            )],
            "<div>\na\n</div>\n",
        ),
        (
            vec![div("", &[], vec![Block::Para(vec![])])],
            "<div>\n\n</div>\n",
        ),
    ];
    for (blocks, expected) in cases {
        assert_eq!(write(blocks)?, expected);
    }
    Ok(())
}
