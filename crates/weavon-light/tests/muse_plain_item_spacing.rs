//! Checks that the Muse writer writes a block right below a plain block in a
//! list item, without an empty line, as between top level blocks.

use weavon_ast::{Attr, Block, Inline, ListAttributes, Meta, Pandoc};
use weavon_core::{Context, WriterOptions};

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

fn write(blocks: Vec<Block>) -> TestResult<String> {
    let doc = Pandoc {
        meta: Meta::default(),
        blocks,
    };
    let writer = weavon_light::writer("muse").ok_or("Missing writer.")?;
    let output = writer.write(&doc, &WriterOptions::default(), &mut Context::pure())?;
    let mut text = String::from_utf8(output.into_bytes())?;
    if !text.ends_with('\n') {
        text.push('\n');
    }
    Ok(text)
}

fn plain(text: &str) -> Block {
    Block::Plain(vec![Inline::Str(text.into())])
}

fn para(text: &str) -> Block {
    Block::Para(vec![Inline::Str(text.into())])
}

fn item(blocks: Vec<Block>) -> Block {
    Block::BulletList(vec![blocks])
}

#[test]
fn muse_writer_writes_a_block_after_a_plain_item_block_without_a_gap_like_pandoc() -> TestResult {
    let code = Block::CodeBlock(Box::new((Attr::default(), "c".into())));
    let cases = [
        (item(vec![plain("x"), plain("y")]), " - x\n   y\n"),
        (item(vec![plain("x"), para("y")]), " - x\n   y\n"),
        (
            item(vec![plain("x"), plain("y"), plain("z")]),
            " - x\n   y\n   z\n",
        ),
        (
            item(vec![plain("x"), code]),
            " - x\n   <example>\n   c\n   </example>\n",
        ),
        (
            item(vec![
                plain("x"),
                Block::LineBlock(vec![vec![Inline::Str("y".into())]]),
            ]),
            " - x\n   > y\n",
        ),
        (
            Block::ordered_list(
                ListAttributes::default(),
                vec![vec![plain("x"), plain("y")]],
            ),
            " 1. x\n    y\n",
        ),
        (
            item(vec![
                Block::Div(Box::new((Attr::default(), vec![plain("x")]))),
                para("y"),
            ]),
            " - x\n   y\n",
        ),
    ];
    for (block, expected) in cases {
        assert_eq!(write(vec![block])?, expected);
    }
    Ok(())
}

#[test]
fn muse_writer_keeps_the_gap_after_a_paragraph_or_before_a_rule() -> TestResult {
    let cases = [
        (item(vec![para("x"), plain("y")]), " - x\n\n   y\n"),
        (
            item(vec![plain("x"), Block::HorizontalRule]),
            " - x\n\n   ----\n",
        ),
        (
            item(vec![plain("x"), Block::BlockQuote(vec![para("q")])]),
            " - x\n\n   <quote>\n   q\n   </quote>\n",
        ),
    ];
    for (block, expected) in cases {
        assert_eq!(write(vec![block])?, expected);
    }
    Ok(())
}
