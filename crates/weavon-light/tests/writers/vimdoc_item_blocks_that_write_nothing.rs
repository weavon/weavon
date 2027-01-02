//! Checks the blank lines between the blocks of a Vimdoc list item when some
//! blocks write nothing, as Pandoc does.

use weavon_ast::{Attr, Block, Inline};

use super::{TestResult, write};

fn code() -> Block {
    Block::CodeBlock(Box::new((Attr::default(), "c".into())))
}

fn table_without_rows() -> Block {
    table! { [AlignDefault], body: vec![] }
}

#[test]
fn a_block_that_writes_nothing_keeps_the_blank_line_before_it_like_pandoc() -> TestResult {
    let empty = || Block::Plain(vec![]);
    for (item, expected) in rows! {
        ast! { Div[Para[] empty()] Plain["x"] } => "- \n\n  x\n";
        ast! { Div[Para[]] empty() Plain["x"] } => "- \n\n  x\n";
        ast! { Para[] empty() Plain["x"] } => "- \n\n  x\n";
        ast! { Para["x"] empty() Plain["y"] } => "- x\n\n  y\n";
        ast! { Para["x"] Div[empty()] Plain["y"] } => "- x\n\n  y\n";
        ast! { Div[Para["x"] empty()] Plain["y"] } => "- x\n\n  y\n";
        ast! { Plain["x"] Div[] Plain["y"] } => "- x\n  y\n";
    } {
        assert_eq!(
            write("vimdoc", vec![Block::BulletList(vec![item.clone()])])?,
            expected,
            "{item:?}"
        );
    }
    Ok(())
}

#[test]
fn a_table_without_rows_writes_the_blank_line_before_it_like_pandoc() -> TestResult {
    for (item, expected) in rows! {
        ast! { Div[Para[]] table_without_rows() } => "- \n\n";
        ast! { Para[] table_without_rows() } => "- \n\n";
        ast! { Para["x"] table_without_rows() } => "- x\n\n";
        ast! { Para["x"] Plain[] table_without_rows() } => "- x\n\n";
        ast! { Plain["x"] table_without_rows() } => "- x\n";
        ast! { Plain[] table_without_rows() } => "- \n";
    } {
        assert_eq!(
            write("vimdoc", vec![Block::BulletList(vec![item.clone()])])?,
            expected,
            "{item:?}"
        );
    }
    Ok(())
}

#[test]
fn code_or_a_line_block_at_the_end_of_a_div_is_plain_like_pandoc() -> TestResult {
    let line_block = Block::LineBlock(vec![vec![Inline::Str("x".into())]]);
    for (item, expected) in rows! {
        ast! { Div[code()] Para["y"] } => "- >\n      c\n<\n  y\n";
        ast! { Div[Div[code()]] Plain["y"] } => "- >\n      c\n<\n  y\n";
        ast! { Div[line_block] Plain["y"] } => "- x\n  y\n";
    } {
        assert_eq!(
            write("vimdoc", vec![Block::BulletList(vec![item.clone()])])?,
            expected,
            "{item:?}"
        );
    }
    Ok(())
}
