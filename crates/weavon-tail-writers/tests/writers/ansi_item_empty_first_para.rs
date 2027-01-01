//! Checks that the ANSI writer drops empty paragraphs at the start of a list
//! item, as Pandoc does.

use weavon_ast::{Attr, Block, Inline, ListAttributes};

use super::{TestResult, write_visible};

fn plain(text: &str) -> Block {
    Block::Plain(vec![Inline::Str(text.into())])
}

fn bullet(item: Vec<Block>) -> Vec<Block> {
    vec![Block::BulletList(vec![item])]
}

#[test]
fn ansi_writer_drops_empty_first_paragraph_in_item_like_pandoc() -> TestResult {
    let cases = [
        vec![Block::Plain(vec![]), plain("x")],
        vec![Block::Para(vec![]), plain("x")],
        vec![Block::Plain(vec![]), Block::Plain(vec![]), plain("x")],
    ];
    for item in cases {
        assert_eq!(write_visible("ansi", bullet(item))?, "• x");
    }
    assert_eq!(
        write_visible(
            "ansi",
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
fn ansi_writer_keeps_other_empty_first_blocks_in_item() -> TestResult {
    assert_eq!(
        write_visible("ansi", bullet(vec![Block::Plain(vec![])]))?,
        "• "
    );
    assert_eq!(
        write_visible(
            "ansi",
            bullet(vec![Block::Plain(vec![Inline::Space]), plain("x")])
        )?,
        "• \n\n  x"
    );
    assert_eq!(
        write_visible(
            "ansi",
            bullet(vec![Block::header(1, Attr::default(), vec![]), plain("x")])
        )?,
        "• \n\n  x"
    );
    Ok(())
}
