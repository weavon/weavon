//! Checks how the txt2tags writer lays out nested lists and empty items.

use weavon_ast::{Attr, Block, Inline, ListAttributes, Meta, Pandoc};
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

fn para(text: &str) -> Block {
    Block::Para(vec![Inline::Str(text.into())])
}

fn bullets(items: Vec<Vec<Block>>) -> Block {
    Block::BulletList(items)
}

fn numbers(items: Vec<Vec<Block>>) -> Block {
    Block::ordered_list(ListAttributes::default(), items)
}

#[test]
fn t2t_writer_indents_a_nested_list_by_its_depth_like_pandoc() -> TestResult {
    let code = Block::CodeBlock(Box::new((Attr::default(), "x".into())));
    let cases = [
        (
            bullets(vec![vec![bullets(vec![vec![plain("a")]])]]),
            "-   - a\n",
        ),
        (
            bullets(vec![vec![bullets(vec![
                vec![plain("a")],
                vec![plain("b")],
            ])]]),
            "-   - a\n  - b\n",
        ),
        (
            bullets(vec![vec![bullets(vec![vec![bullets(vec![vec![plain(
                "a",
            )]])]])]]),
            "-   -     - a\n",
        ),
        (
            bullets(vec![vec![numbers(vec![
                vec![plain("a")],
                vec![plain("b")],
            ])]]),
            "-   + a\n  + b\n",
        ),
        (
            bullets(vec![vec![bullets(vec![vec![plain("b")]]), plain("a")]]),
            "-   - b\na\n",
        ),
        (
            bullets(vec![vec![
                plain("a"),
                bullets(vec![vec![para("b"), para("c")]]),
            ]]),
            "- a\n  - b\nc\n",
        ),
        (
            bullets(vec![vec![plain("a"), bullets(vec![vec![code]])]]),
            "- a\n  - ```\nx\n```\n",
        ),
    ];
    for (block, expected) in cases {
        assert_eq!(write(vec![block])?, expected);
    }
    Ok(())
}

#[test]
fn t2t_writer_keeps_the_space_of_an_empty_item_unless_a_nested_list_ends_there() -> TestResult {
    let div = |blocks| Block::Div(Box::new((Attr::default(), blocks)));
    let cases = [
        (bullets(vec![vec![]]), "- \n"),
        (bullets(vec![vec![], vec![plain("a")]]), "- \n- a\n"),
        (bullets(vec![vec![bullets(vec![vec![]])]]), "-   -\n"),
        (
            bullets(vec![vec![bullets(vec![vec![], vec![plain("a")]])]]),
            "-   - \n  - a\n",
        ),
        (
            bullets(vec![vec![plain("a"), bullets(vec![vec![], vec![]])]]),
            "- a\n  - \n  -\n",
        ),
        (
            bullets(vec![vec![bullets(vec![vec![bullets(vec![])]])]]),
            "-   -\n",
        ),
        (
            bullets(vec![vec![bullets(vec![vec![Block::Plain(vec![])]])]]),
            "-   -\n",
        ),
        (
            bullets(vec![
                vec![bullets(vec![vec![], vec![bullets(vec![])]])],
                vec![plain("z")],
            ]),
            "-   - \n  -\n- z\n",
        ),
        (
            bullets(vec![
                vec![div(vec![bullets(vec![vec![], vec![]])])],
                vec![plain("z")],
            ]),
            "-   - \n  -\n- z\n",
        ),
    ];
    for (block, expected) in cases {
        assert_eq!(write(vec![block])?, expected);
    }
    Ok(())
}

#[test]
fn t2t_writer_keeps_a_flat_list_at_the_margin() -> TestResult {
    assert_eq!(
        write(vec![bullets(vec![vec![plain("a")], vec![plain("b")]])])?,
        "- a\n- b\n"
    );
    assert_eq!(
        write(vec![bullets(vec![vec![
            plain("a"),
            bullets(vec![vec![plain("b")]])
        ]])])?,
        "- a\n  - b\n"
    );
    Ok(())
}
