//! Checks how the MediaWiki writer writes a div whose blocks write nothing.

use weavon_ast::{Attr, Block, Format, Inline};

use super::{TestResult, write};

fn div(blocks: Vec<Block>) -> Block {
    Block::Div(Box::new((Attr::default(), blocks)))
}

fn para(text: &str) -> Block {
    Block::Para(vec![Inline::Str(text.into())])
}

fn raw(format: &str, text: &str) -> Block {
    Block::raw_block(Format(format.into()), text.into())
}

#[test]
fn mediawiki_writer_writes_no_line_inside_a_div_of_blank_blocks_like_pandoc() -> TestResult {
    let cases = [
        (vec![div(vec![Block::Plain(vec![])])], "<div>\n</div>\n"),
        (
            vec![div(vec![Block::Plain(vec![]), Block::Plain(vec![])])],
            "<div>\n</div>\n",
        ),
        (
            vec![div(vec![Block::Plain(vec![Inline::Str("".into())])])],
            "<div>\n</div>\n",
        ),
        (vec![div(vec![raw("html", "")])], "<div>\n</div>\n"),
        (vec![div(vec![raw("latex", "x")])], "<div>\n</div>\n"),
        (vec![div(vec![raw("mediawiki", "")])], "<div>\n</div>\n"),
        (vec![div(vec![raw("mediawiki", "x")])], "<div>\nx\n</div>\n"),
        (vec![div(vec![Block::Para(vec![])])], "<div>\n\n</div>\n"),
        (
            vec![div(vec![Block::BulletList(vec![])])],
            "<div>\n\n</div>\n",
        ),
        (vec![div(vec![])], "<div>\n</div>\n"),
        (
            vec![div(vec![Block::Plain(vec![Inline::Space])])],
            "<div>\n</div>\n",
        ),
        (
            vec![div(vec![Block::Plain(vec![Inline::SoftBreak])])],
            "<div>\n</div>\n",
        ),
        (vec![div(vec![raw("html", "\n")])], "<div>\n\n</div>\n"),
        (vec![div(vec![raw("mediawiki", "\n")])], "<div>\n\n</div>\n"),
        (
            vec![div(vec![raw("mediawiki", "\n\n")])],
            "<div>\n\n\n</div>\n",
        ),
        (
            vec![div(vec![raw("mediawiki", ""), para("x")])],
            "<div>\nx\n\n</div>\n",
        ),
        (vec![para("a"), raw("mediawiki", ""), para("b")], "a\n\nb\n"),
        (vec![para("a"), raw("html", ""), para("b")], "a\n\nb\n"),
    ];
    for (blocks, expected) in cases {
        assert_eq!(write("mediawiki", blocks)?, expected);
    }
    Ok(())
}
