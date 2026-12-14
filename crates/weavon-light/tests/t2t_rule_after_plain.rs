//! Checks that the txt2tags writer puts an empty line between a plain block
//! and a horizontal rule below it, as Pandoc does.

use weavon_ast::{Block, Inline, Meta, Pandoc};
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
fn t2t_writer_separates_rule_from_plain_like_pandoc() -> TestResult {
    assert_eq!(
        write(vec![plain("a"), Block::HorizontalRule])?,
        format!("a\n\n{RULE}\n")
    );
    assert_eq!(
        write(vec![plain("a"), Block::HorizontalRule, plain("b")])?,
        format!("a\n\n{RULE}\n\nb\n")
    );
    assert_eq!(
        write(vec![Block::BlockQuote(vec![
            plain("a"),
            Block::HorizontalRule
        ])])?,
        format!("a\n\n{RULE}\n")
    );
    Ok(())
}

#[test]
fn t2t_writer_keeps_other_spacing_around_rule() -> TestResult {
    assert_eq!(write(vec![plain("a"), plain("b")])?, "a\nb\n");
    assert_eq!(
        write(vec![
            Block::Para(vec![Inline::Str("a".into())]),
            Block::HorizontalRule
        ])?,
        format!("a\n\n\n{RULE}\n")
    );
    Ok(())
}
