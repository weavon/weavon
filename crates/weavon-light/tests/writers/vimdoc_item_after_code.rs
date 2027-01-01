//! Checks that the Vimdoc writer puts a block right below a code block or a
//! line block in the same list item, without an empty line, as Pandoc does.

use weavon_ast::{Attr, Block, Inline};

use super::{TestResult, write};

fn str(text: &str) -> Vec<Inline> {
    vec![Inline::Str(text.into())]
}

fn code(text: &str) -> Block {
    Block::CodeBlock(Box::new((Attr::default(), text.into())))
}

fn bullet(item: Vec<Block>) -> Vec<Block> {
    vec![Block::BulletList(vec![item])]
}

#[test]
fn vimdoc_writer_puts_block_below_code_in_item_like_pandoc() -> TestResult {
    let cases = [
        (
            vec![code("x"), Block::Plain(str("b"))],
            "- >\n      x\n<\n  b\n",
        ),
        (
            vec![code("x"), Block::Para(str("a"))],
            "- >\n      x\n<\n  a\n",
        ),
        (
            vec![code("x"), code("y")],
            "- >\n      x\n<\n  >\n      y\n<\n",
        ),
        (
            vec![
                code("x"),
                Block::BulletList(vec![vec![Block::Plain(str("b"))]]),
            ],
            "- >\n      x\n<\n  - b\n",
        ),
        (
            vec![Block::LineBlock(vec![str("a")]), Block::Para(str("b"))],
            "- a\n  b\n",
        ),
    ];
    for (item, expected) in cases {
        assert_eq!(write("vimdoc", bullet(item))?, expected);
    }
    Ok(())
}

#[test]
fn vimdoc_writer_keeps_empty_line_before_header_after_code() -> TestResult {
    assert_eq!(
        write(
            "vimdoc",
            bullet(vec![code("x"), Block::header(4, Attr::default(), str("h")),])
        )?,
        format!("- >\n      x\n<\n\n  {:<74}\n", "h")
    );
    Ok(())
}
