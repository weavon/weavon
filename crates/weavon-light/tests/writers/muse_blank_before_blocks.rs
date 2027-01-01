//! Checks the empty line that the Muse writer writes before a quote, a
//! rule or a raw block of another format.

use weavon_ast::{Block, Format, Inline};

use super::{TestResult, write};

fn plain(text: &str) -> Block {
    Block::Plain(vec![Inline::Str(text.into())])
}

fn para(text: &str) -> Block {
    Block::Para(vec![Inline::Str(text.into())])
}

fn html(text: &str) -> Block {
    Block::raw_block(Format("html".into()), text.into())
}

#[test]
fn muse_writer_writes_an_empty_line_before_quotes_rules_and_raw_blocks_like_pandoc() -> TestResult {
    let quote = |blocks: Vec<Block>| Block::BlockQuote(blocks);
    let bullets = |items: Vec<Vec<Block>>| Block::BulletList(items);
    let cases = [
        (
            vec![bullets(vec![vec![quote(vec![para("a")])]])],
            " - \n\n   <quote>\n   a\n   </quote>\n",
        ),
        (
            vec![bullets(vec![vec![Block::HorizontalRule, para("b")]])],
            " - \n\n   ----\n\n   b\n",
        ),
        (
            vec![bullets(vec![vec![html("x")]])],
            " - \n\n   <literal style=\"html\">\n   x\n   </literal>\n",
        ),
        (
            vec![Block::DefinitionList(vec![(
                vec![Inline::Str("t".into())],
                vec![vec![Block::HorizontalRule]],
            )])],
            " t :: \n\n      ----\n",
        ),
        (
            vec![quote(vec![quote(vec![para("a")])])],
            "<quote>\n\n<quote>\na\n</quote>\n</quote>\n",
        ),
        (
            vec![quote(vec![html("x")])],
            "<quote>\n\n<literal style=\"html\">\nx\n</literal>\n</quote>\n",
        ),
        (
            vec![quote(vec![Block::HorizontalRule])],
            "<quote>\n\n----\n</quote>\n",
        ),
        (
            vec![plain("a"), quote(vec![para("b")])],
            "a\n\n<quote>\nb\n</quote>\n",
        ),
        (vec![quote(vec![para("a")])], "<quote>\na\n</quote>\n"),
        (
            vec![para("a"), quote(vec![para("b")])],
            "a\n\n<quote>\nb\n</quote>\n",
        ),
        (
            vec![bullets(vec![vec![plain("a"), quote(vec![para("b")])]])],
            " - a\n\n   <quote>\n   b\n   </quote>\n",
        ),
    ];
    for (blocks, expected) in cases {
        assert_eq!(write("muse", blocks)?, expected);
    }
    Ok(())
}
