//! Checks that the txt2tags writer puts one empty line after a code block
//! and two after a div that ends in one, as Pandoc does.

use weavon_ast::{Attr, Block, Inline};

use super::{TestResult, write};

const CODE: &str = "```\nx\n```\n";

fn plain(text: &str) -> Block {
    Block::Plain(vec![Inline::Str(text.into())])
}

fn code() -> Block {
    Block::CodeBlock(Box::new((Attr::default(), "x".into())))
}

fn div(blocks: Vec<Block>) -> Block {
    Block::Div(Box::new((Attr::default(), blocks)))
}

#[test]
fn t2t_writer_puts_one_empty_line_after_code_like_pandoc() -> TestResult {
    for block in [
        plain("b"),
        Block::header(1, Attr::default(), ast! { "b" }),
        Block::BulletList(vec![ast! { Plain["b"] }]),
        div(ast! { Plain["b"] }),
    ] {
        let text = write("t2t", vec![code(), block])?;
        assert!(text.starts_with(&format!("{CODE}\n")), "{text:?}");
        assert!(!text.starts_with(&format!("{CODE}\n\n")), "{text:?}");
    }
    Ok(())
}

#[test]
fn t2t_writer_puts_two_empty_lines_after_div_ending_in_code_like_pandoc() -> TestResult {
    assert_rows! { write("t2t")?:
        ast! { Div[code()] Para["b"] } => format!("{CODE}\n\nb\n");
        ast! { Div[code()] code() } => format!("{CODE}\n\n{CODE}");
    }
    Ok(())
}

#[test]
fn t2t_writer_keeps_spacing_inside_div_and_before_rule() -> TestResult {
    assert_rows! { write("t2t")?:
        ast! { Div[code() Plain["b"]] } => format!("{CODE}\nb\n");
        ast! { code() HorizontalRule } => format!("{CODE}\n\n--------------------\n");
    }
    Ok(())
}
