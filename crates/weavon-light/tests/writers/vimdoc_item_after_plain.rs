//! Checks that the Vimdoc writer puts a block right below a plain block in
//! the same list item, without an empty line, as Pandoc does.

use weavon_ast::{Attr, Block, Inline, ListAttributes};

use super::{TestResult, write};

fn str(text: &str) -> Vec<Inline> {
    vec![Inline::Str(text.into())]
}

fn bullet(item: Vec<Block>) -> Vec<Block> {
    vec![Block::BulletList(vec![item])]
}

#[test]
fn vimdoc_writer_puts_block_below_plain_in_item_like_pandoc() -> TestResult {
    let code = Block::CodeBlock(Box::new((Attr::default(), "x".into())));
    let cases = [
        (
            vec![Block::Plain(str("a")), Block::Plain(str("b"))],
            "- a\n  b\n",
        ),
        (
            vec![Block::Plain(str("a")), Block::Para(str("b"))],
            "- a\n  b\n",
        ),
        (vec![Block::Plain(str("a")), code], "- a\n  >\n      x\n<\n"),
        (
            vec![
                Block::Plain(str("a")),
                Block::BlockQuote(vec![Block::Para(str("b"))]),
            ],
            "- a\n    b\n",
        ),
        (
            vec![
                Block::Plain(str("x")),
                Block::Plain(str("y")),
                Block::Plain(str("z")),
            ],
            "- x\n  y\n  z\n",
        ),
    ];
    for (item, expected) in cases {
        assert_eq!(write("vimdoc", bullet(item))?, expected);
    }
    assert_eq!(
        write(
            "vimdoc",
            vec![Block::ordered_list(
                ListAttributes::default(),
                vec![vec![Block::Plain(str("a")), Block::Plain(str("b"))]]
            )]
        )?,
        "1. a\n   b\n"
    );
    Ok(())
}

#[test]
fn vimdoc_writer_keeps_empty_line_after_para_and_before_header() -> TestResult {
    assert_eq!(
        write(
            "vimdoc",
            bullet(vec![Block::Para(str("a")), Block::Plain(str("b"))])
        )?,
        "- a\n\n  b\n"
    );
    assert_eq!(
        write(
            "vimdoc",
            bullet(vec![
                Block::Plain(str("a")),
                Block::header(4, Attr::default(), str("b")),
            ])
        )?,
        format!("- a\n\n  {:<74}\n", "b")
    );
    Ok(())
}
