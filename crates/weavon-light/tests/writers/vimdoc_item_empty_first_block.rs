//! Checks that the Vimdoc writer starts a list item at its first block with
//! text when empty blocks come before it, and keeps an empty first block that
//! writes a blank line, as Pandoc does.

use weavon_ast::{Attr, Block, Caption, Format};

use super::{TestResult, write};

fn bullet(item: Vec<Block>) -> Vec<Block> {
    vec![Block::BulletList(vec![item])]
}

#[test]
fn vimdoc_writer_skips_empty_blocks_at_item_start_like_pandoc() -> TestResult {
    let html = || Block::RawBlock(Box::new((Format("html".into()), "x".into())));
    for (item, expected) in rows! {
        ast! { Plain[] Plain["x"] } => "- x\n";
        ast! { Div[] Plain["x"] } => "- x\n";
        ast! { html() Plain["b"] } => "- b\n";
        ast! { LineBlock[[]] Plain["x"] } => "- x\n";
        ast! { Plain[] BulletList[[Plain["x"]]] } => "- - x\n";
        ast! { Plain[] Plain[] Plain["x"] } => "- x\n";
    } {
        assert_eq!(write("vimdoc", bullet(item))?, expected);
    }
    assert_rows! { write("vimdoc")?: ast! { OrderedList[[Plain[] Plain["x"]]] } => "1. x\n"; }
    Ok(())
}

#[test]
fn vimdoc_writer_keeps_empty_item_and_empty_first_para() -> TestResult {
    assert_rows! { write("vimdoc")?:
        bullet(vec![Block::Plain(vec![])]) => "- \n";
        bullet(ast! { Para[] Para["x"] }) => "- \n\n  x\n";
    }
    Ok(())
}

#[test]
fn vimdoc_writer_keeps_first_block_that_writes_a_blank_line_like_pandoc() -> TestResult {
    let div = |blocks| Block::Div(Box::new((Attr::default(), blocks)));
    let kept = "- \n\n  x\n";
    for (first, expected) in rows! {
        div(ast! { Para[] }) => kept;
        div(ast! { Div[Para[]] }) => kept;
        div(ast! { Plain[] Para[] }) => kept;
        div(ast! { Plain[] }) => "- x\n";
        Block::BlockQuote(vec![]) => kept;
        Block::BulletList(vec![]) => kept;
        Block::Figure(Box::new((Attr::default(), Caption::default(), ast! { Para[] }))) => kept;
    } {
        assert_eq!(
            write("vimdoc", bullet(ast! { (first.clone()) Plain["x"] }))?,
            expected,
            "{first:?}"
        );
    }
    Ok(())
}
