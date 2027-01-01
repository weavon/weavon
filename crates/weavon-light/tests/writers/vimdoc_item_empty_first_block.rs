//! Checks that the Vimdoc writer starts a list item at its first block with
//! text when empty blocks come before it, and keeps an empty first block that
//! writes a blank line, as Pandoc does.

use weavon_ast::{Attr, Block, Caption, Format, Inline, ListAttributes};

use super::{TestResult, write};

fn plain(text: &str) -> Block {
    Block::Plain(vec![Inline::Str(text.into())])
}

fn bullet(item: Vec<Block>) -> Vec<Block> {
    vec![Block::BulletList(vec![item])]
}

#[test]
fn vimdoc_writer_skips_empty_blocks_at_item_start_like_pandoc() -> TestResult {
    let html = || Block::RawBlock(Box::new((Format("html".into()), "x".into())));
    let cases = [
        (vec![Block::Plain(vec![]), plain("x")], "- x\n"),
        (
            vec![Block::Div(Box::new((Attr::default(), vec![]))), plain("x")],
            "- x\n",
        ),
        (vec![html(), plain("b")], "- b\n"),
        (vec![Block::LineBlock(vec![vec![]]), plain("x")], "- x\n"),
        (
            vec![
                Block::Plain(vec![]),
                Block::BulletList(vec![vec![plain("x")]]),
            ],
            "- - x\n",
        ),
        (
            vec![Block::Plain(vec![]), Block::Plain(vec![]), plain("x")],
            "- x\n",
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
                vec![vec![Block::Plain(vec![]), plain("x")]]
            )]
        )?,
        "1. x\n"
    );
    Ok(())
}

#[test]
fn vimdoc_writer_keeps_empty_item_and_empty_first_para() -> TestResult {
    assert_eq!(write("vimdoc", bullet(vec![Block::Plain(vec![])]))?, "- \n");
    assert_eq!(
        write(
            "vimdoc",
            bullet(vec![
                Block::Para(vec![]),
                Block::Para(vec![Inline::Str("x".into())])
            ])
        )?,
        "- \n\n  x\n"
    );
    Ok(())
}

#[test]
fn vimdoc_writer_keeps_first_block_that_writes_a_blank_line_like_pandoc() -> TestResult {
    let div = |blocks| Block::Div(Box::new((Attr::default(), blocks)));
    let kept = "- \n\n  x\n";
    let cases = [
        (div(vec![Block::Para(vec![])]), kept),
        (div(vec![div(vec![Block::Para(vec![])])]), kept),
        (div(vec![Block::Plain(vec![]), Block::Para(vec![])]), kept),
        (div(vec![Block::Plain(vec![])]), "- x\n"),
        (Block::BlockQuote(vec![]), kept),
        (Block::BulletList(vec![]), kept),
        (
            Block::Figure(Box::new((
                Attr::default(),
                Caption::default(),
                vec![Block::Para(vec![])],
            ))),
            kept,
        ),
    ];
    for (first, expected) in cases {
        assert_eq!(
            write("vimdoc", bullet(vec![first.clone(), plain("x")]))?,
            expected,
            "{first:?}"
        );
    }
    Ok(())
}
