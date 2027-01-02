//! Checks that the Vimdoc writer puts a block right below a code block or a
//! line block in the same list item, without an empty line, as Pandoc does.

use weavon_ast::{Attr, Block, Inline};

use super::{TestResult, write};

fn str(text: &str) -> Vec<Inline> {
    vec![Inline::Str(text.into())]
}

fn bullet(item: Vec<Block>) -> Vec<Block> {
    vec![Block::BulletList(vec![item])]
}

#[test]
fn vimdoc_writer_puts_block_below_code_in_item_like_pandoc() -> TestResult {
    for (item, expected) in rows! {
        ast! { CodeBlock "x" (Block::Plain(str("b"))) } => "- >\n      x\n<\n  b\n";
        ast! { CodeBlock "x" (Block::Para(str("a"))) } => "- >\n      x\n<\n  a\n";
        ast! { CodeBlock "x" CodeBlock "y" } => "- >\n      x\n<\n  >\n      y\n<\n";
        ast! { CodeBlock "x" BulletList[[(Block::Plain(str("b")))]] } => "- >\n      x\n<\n  - b\n";
        vec![Block::LineBlock(vec![str("a")]), Block::Para(str("b"))] => "- a\n  b\n";
    } {
        assert_eq!(write("vimdoc", bullet(item))?, expected);
    }
    Ok(())
}

#[test]
fn vimdoc_writer_keeps_empty_line_before_header_after_code() -> TestResult {
    assert_rows! { write("vimdoc")?:
        bullet(ast! { CodeBlock "x" (Block::header(4, Attr::default(), str("h"))) })
            => format!("- >\n      x\n<\n\n  {:<74}\n", "h");
    }
    Ok(())
}
