//! Checks that the txt2tags writer indents a definition list inside a list
//! item to the depth of the item, as Pandoc does.

use weavon_ast::{Block, Inline, ListAttributes, Meta, Pandoc};
use weavon_core::{Context, WriterOptions};

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

fn write(blocks: Vec<Block>) -> TestResult<String> {
    let doc = Pandoc {
        meta: Meta::default(),
        blocks,
    };
    let writer = weavon_light::writer("t2t").ok_or("Missing writer.")?;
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

fn definitions(items: &[(&str, &[&str])]) -> Block {
    Block::DefinitionList(
        items
            .iter()
            .map(|(term, defs)| {
                (
                    vec![Inline::Str((*term).into())],
                    defs.iter().map(|d| vec![plain(d)]).collect(),
                )
            })
            .collect(),
    )
}

#[test]
fn t2t_writer_indents_definition_list_in_item_like_pandoc() -> TestResult {
    let td = || definitions(&[("t", &["d"])]);
    let tl = |items| {
        Block::DefinitionList(vec![(
            vec![Inline::Str("t".into())],
            vec![vec![Block::BulletList(items)]],
        )])
    };
    let cases = [
        (
            Block::BulletList(vec![vec![plain("a"), td()]]),
            "- a\n  : **t**\n    d\n",
        ),
        (Block::BulletList(vec![vec![td()]]), "-   : **t**\n    d\n"),
        (
            Block::BulletList(vec![vec![plain("a"), td()], vec![plain("b")]]),
            "- a\n  : **t**\n    d\n- b\n",
        ),
        (
            Block::BulletList(vec![vec![
                plain("a"),
                definitions(&[("t", &["d", "e"]), ("u", &["f"])]),
            ]]),
            "- a\n  : **t**\n    d\n    e\n  : **u**\n    f\n",
        ),
        (
            Block::BulletList(vec![vec![Block::BulletList(vec![vec![plain("a"), td()]])]]),
            "-   - a\n    : **t**\n      d\n",
        ),
        (
            Block::ordered_list(ListAttributes::default(), vec![vec![td(), plain("z")]]),
            "+   : **t**\n    d\nz\n",
        ),
        (
            Block::BulletList(vec![vec![
                plain("a"),
                tl(vec![vec![plain("x")], vec![plain("y")]]),
            ]]),
            "- a\n  : **t**\n        - x\n    - y\n",
        ),
        (
            Block::BulletList(vec![vec![Block::BulletList(vec![vec![
                plain("a"),
                tl(vec![vec![plain("x")]]),
            ]])]]),
            "-   - a\n    : **t**\n            - x\n",
        ),
    ];
    for (block, expected) in cases {
        assert_eq!(write(vec![block])?, expected);
    }
    Ok(())
}

#[test]
fn t2t_writer_keeps_top_level_definition_list() -> TestResult {
    assert_eq!(
        write(vec![definitions(&[("t", &["d"])])])?,
        ": **t**\n  d\n"
    );
    Ok(())
}
