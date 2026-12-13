//! Checks that the Muse writer starts a list that opens a list item on the
//! marker line of that item.

use weavon_ast::{Block, Inline, ListAttributes, Meta, Pandoc};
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

fn bullets(items: Vec<Vec<Block>>) -> Block {
    Block::BulletList(items)
}

fn numbers(items: Vec<Vec<Block>>) -> Block {
    Block::ordered_list(ListAttributes::default(), items)
}

#[test]
fn muse_writer_starts_a_list_that_opens_an_item_on_the_marker_line_like_pandoc() -> TestResult {
    let cases = [
        (
            bullets(vec![vec![bullets(vec![vec![plain("a")]])]]),
            " - - a\n",
        ),
        (
            bullets(vec![vec![bullets(vec![
                vec![plain("a")],
                vec![plain("b")],
            ])]]),
            " - - a\n   - b\n",
        ),
        (
            bullets(vec![vec![bullets(vec![vec![plain("x"), plain("y")]])]]),
            " - - x\n     y\n",
        ),
        (
            bullets(vec![vec![bullets(vec![vec![bullets(vec![vec![plain(
                "a",
            )]])]])]]),
            " - - - a\n",
        ),
        (
            bullets(vec![vec![numbers(vec![
                vec![plain("a")],
                vec![plain("b")],
            ])]]),
            " - 1. a\n   2. b\n",
        ),
        (
            numbers(vec![vec![bullets(vec![vec![plain("a")]])]]),
            " 1. - a\n",
        ),
        (
            bullets(vec![vec![bullets(vec![vec![plain("a")]]), plain("b")]]),
            " - - a\n\n   b\n",
        ),
        (
            bullets(vec![
                vec![bullets(vec![vec![plain("a")]])],
                vec![plain("c")],
            ]),
            " - - a\n - c\n",
        ),
        (
            Block::BlockQuote(vec![bullets(vec![vec![bullets(vec![vec![plain("a")]])]])]),
            "<quote>\n - - a\n</quote>\n",
        ),
    ];
    for (block, expected) in cases {
        assert_eq!(write(vec![block])?, expected);
    }
    Ok(())
}

#[test]
fn muse_writer_keeps_a_list_after_a_plain_block_on_its_own_line() -> TestResult {
    assert_eq!(
        write(vec![bullets(vec![vec![
            plain("x"),
            bullets(vec![vec![plain("a")]])
        ]])])?,
        " - x\n   - a\n"
    );
    Ok(())
}
