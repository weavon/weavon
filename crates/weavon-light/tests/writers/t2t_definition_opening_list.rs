//! Checks that the txt2tags writer indents the first line of a list that
//! opens a definition two more spaces, as Pandoc does.

use weavon_ast::{Block, Inline, ListAttributes};

use super::{TestResult, write};

fn plain(text: &str) -> Block {
    Block::Plain(vec![Inline::Str(text.into())])
}

fn definition(term: &str, definitions: Vec<Vec<Block>>) -> (Vec<Inline>, Vec<Vec<Block>>) {
    (vec![Inline::Str(term.into())], definitions)
}

#[test]
fn t2t_writer_indents_first_line_of_opening_list_like_pandoc() -> TestResult {
    let cases = [
        (
            Block::DefinitionList(vec![definition(
                "t",
                vec![vec![Block::BulletList(vec![vec![plain("a")]])]],
            )]),
            ": **t**\n    - a\n",
        ),
        (
            Block::DefinitionList(vec![definition(
                "t",
                vec![vec![Block::BulletList(vec![
                    vec![plain("a")],
                    vec![plain("b")],
                ])]],
            )]),
            ": **t**\n    - a\n  - b\n",
        ),
        (
            Block::DefinitionList(vec![definition(
                "t",
                vec![vec![Block::ordered_list(
                    ListAttributes::default(),
                    vec![vec![plain("a")], vec![plain("b")]],
                )]],
            )]),
            ": **t**\n    + a\n  + b\n",
        ),
        (
            Block::DefinitionList(vec![definition(
                "t",
                vec![vec![
                    Block::BulletList(vec![vec![plain("a")]]),
                    Block::Para(vec![Inline::Str("b".into())]),
                ]],
            )]),
            ": **t**\n    - a\nb\n",
        ),
        (
            Block::DefinitionList(vec![
                definition("t", vec![vec![Block::BulletList(vec![vec![plain("a")]])]]),
                definition("u", vec![vec![plain("d")]]),
            ]),
            ": **t**\n    - a\n: **u**\n  d\n",
        ),
    ];
    for (block, expected) in cases {
        assert_eq!(write("t2t", vec![block])?, expected);
    }
    Ok(())
}

#[test]
fn t2t_writer_keeps_a_list_after_definition_text() -> TestResult {
    let block = Block::DefinitionList(vec![definition(
        "t",
        vec![vec![plain("a"), Block::BulletList(vec![vec![plain("b")]])]],
    )]);
    assert_eq!(write("t2t", vec![block])?, ": **t**\n  a\n  - b\n");
    Ok(())
}
