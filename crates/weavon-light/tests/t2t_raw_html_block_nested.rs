//! Checks that the txt2tags writer tags a raw HTML block inside a list item
//! or a definition instead of dropping it.

use weavon_ast::{Block, Format, Inline, ListAttributes, Meta, Pandoc};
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

fn raw(format: &str, text: &str) -> Block {
    Block::RawBlock(Box::new((Format(format.into()), text.into())))
}

fn plain(text: &str) -> Block {
    Block::Plain(vec![Inline::Str(text.into())])
}

fn bullets(items: Vec<Vec<Block>>) -> Block {
    Block::BulletList(items)
}

#[test]
fn t2t_writer_tags_raw_html_block_in_list_like_pandoc() -> TestResult {
    let cases = [
        (
            bullets(vec![vec![raw("html", "x")]]),
            "- \"\"\"\nx\n\"\"\"\n",
        ),
        (
            bullets(vec![vec![raw("html", "<b>x</b>")]]),
            "- \"\"\"\n<b>x</b>\n\"\"\"\n",
        ),
        (
            bullets(vec![vec![raw("HTML", "x")]]),
            "- \"\"\"\nx\n\"\"\"\n",
        ),
        (
            bullets(vec![vec![raw("html", "x\n")]]),
            "- \"\"\"\nx\n\n\"\"\"\n",
        ),
        (
            bullets(vec![vec![raw("html", "a\nb")]]),
            "- \"\"\"\na\nb\n\"\"\"\n",
        ),
        (
            bullets(vec![vec![raw("html", "x")], vec![plain("b")]]),
            "- \"\"\"\nx\n\"\"\"\n- b\n",
        ),
        (
            bullets(vec![vec![plain("x"), raw("html", "<b>")]]),
            "- x\n\"\"\"\n<b>\n\"\"\"\n",
        ),
        (
            bullets(vec![vec![raw("html", "x"), raw("html", "y")]]),
            "- \"\"\"\nx\n\"\"\"\n\"\"\"\ny\n\"\"\"\n",
        ),
        (
            bullets(vec![vec![
                plain("a"),
                bullets(vec![vec![raw("html", "x")]]),
            ]]),
            "- a\n  - \"\"\"\nx\n\"\"\"\n",
        ),
        (
            Block::ordered_list(ListAttributes::default(), vec![vec![raw("html", "x")]]),
            "+ \"\"\"\nx\n\"\"\"\n",
        ),
        (
            Block::DefinitionList(vec![(
                vec![Inline::Str("t".into())],
                vec![vec![raw("html", "x")]],
            )]),
            ": **t**\n  \"\"\"\nx\n\"\"\"\n",
        ),
    ];
    for (block, expected) in cases {
        assert_eq!(write(vec![block])?, expected);
    }
    Ok(())
}
