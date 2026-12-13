//! Checks that the txt2tags writer gives a horizontal rule in a list item a
//! line of its own, as Pandoc does.

use weavon_ast::{Block, Inline, ListAttributes, Meta, Pandoc};
use weavon_core::{Context, WriterOptions};

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

const RULE: &str = "--------------------";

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

#[test]
fn t2t_writer_puts_rule_that_opens_item_on_next_line_like_pandoc() -> TestResult {
    let rule = Block::HorizontalRule;
    let cases = [
        (
            Block::BulletList(vec![vec![rule.clone()]]),
            format!("- \n{RULE}\n"),
        ),
        (
            Block::BulletList(vec![vec![rule.clone()], vec![plain("b")]]),
            format!("- \n{RULE}\n- b\n"),
        ),
        (
            Block::BulletList(vec![vec![rule.clone(), plain("a")]]),
            format!("- \n{RULE}\na\n"),
        ),
        (
            Block::ordered_list(ListAttributes::default(), vec![vec![rule.clone()]]),
            format!("+ \n{RULE}\n"),
        ),
    ];
    for (block, expected) in cases {
        assert_eq!(write(vec![block])?, expected);
    }
    Ok(())
}

#[test]
fn t2t_writer_puts_blank_line_before_later_rule_in_item_like_pandoc() -> TestResult {
    let rule = Block::HorizontalRule;
    let cases = [
        (
            Block::BulletList(vec![vec![plain("a"), rule.clone()]]),
            format!("- a\n\n{RULE}\n"),
        ),
        (
            Block::BulletList(vec![vec![plain("a"), rule.clone(), plain("c")]]),
            format!("- a\n\n{RULE}\nc\n"),
        ),
        (
            Block::BulletList(vec![vec![rule.clone(), rule.clone()]]),
            format!("- \n{RULE}\n\n{RULE}\n"),
        ),
    ];
    for (block, expected) in cases {
        assert_eq!(write(vec![block])?, expected);
    }
    Ok(())
}
