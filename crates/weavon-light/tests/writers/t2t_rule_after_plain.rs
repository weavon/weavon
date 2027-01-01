//! Checks that the txt2tags writer puts an empty line between a plain block
//! and a horizontal rule below it, as Pandoc does.

use weavon_ast::{Block, Inline};

use super::{TestResult, write};

const RULE: &str = "--------------------";

fn plain(text: &str) -> Block {
    Block::Plain(vec![Inline::Str(text.into())])
}

#[test]
fn t2t_writer_separates_rule_from_plain_like_pandoc() -> TestResult {
    assert_eq!(
        write("t2t", vec![plain("a"), Block::HorizontalRule])?,
        format!("a\n\n{RULE}\n")
    );
    assert_eq!(
        write("t2t", vec![plain("a"), Block::HorizontalRule, plain("b")])?,
        format!("a\n\n{RULE}\n\nb\n")
    );
    assert_eq!(
        write(
            "t2t",
            vec![Block::BlockQuote(vec![plain("a"), Block::HorizontalRule])]
        )?,
        format!("a\n\n{RULE}\n")
    );
    Ok(())
}

#[test]
fn t2t_writer_keeps_other_spacing_around_rule() -> TestResult {
    assert_eq!(write("t2t", vec![plain("a"), plain("b")])?, "a\nb\n");
    assert_eq!(
        write(
            "t2t",
            vec![
                Block::Para(vec![Inline::Str("a".into())]),
                Block::HorizontalRule
            ]
        )?,
        format!("a\n\n\n{RULE}\n")
    );
    Ok(())
}
