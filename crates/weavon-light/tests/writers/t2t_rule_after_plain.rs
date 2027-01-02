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
    assert_rows! { write("t2t")?:
        ast! { Plain["a"] HorizontalRule } => format!("a\n\n{RULE}\n");
        ast! { Plain["a"] HorizontalRule Plain["b"] } => format!("a\n\n{RULE}\n\nb\n");
        ast! { BlockQuote[Plain["a"] HorizontalRule] } => format!("a\n\n{RULE}\n");
    }
    Ok(())
}

#[test]
fn t2t_writer_keeps_other_spacing_around_rule() -> TestResult {
    assert_rows! { write("t2t")?:
        vec![plain("a"), plain("b")] => "a\nb\n";
        ast! { Para["a"] HorizontalRule } => format!("a\n\n\n{RULE}\n");
    }
    Ok(())
}
