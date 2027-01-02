//! Checks that the txt2tags writer drops white space at either end of an
//! inline note, as Pandoc does.

use weavon_ast::{Block, Inline};

use super::{TestResult, write};

fn str(text: &str) -> Inline {
    Inline::Str(text.into())
}

fn noted(note: Vec<Inline>) -> Vec<Block> {
    ast! { Para["a" Note[(Block::Plain(note))]] }
}

#[test]
fn t2t_writer_trims_white_space_in_note_like_pandoc() -> TestResult {
    for (note, expected) in [
        (ast! { _ }, "a()\n"),
        (ast! { SoftBreak }, "a()\n"),
        (ast! { " " }, "a()\n"),
        (ast! { "\t" }, "a()\n"),
        (ast! { _ _ }, "a()\n"),
        (ast! { _ "b" }, "a(b)\n"),
        (ast! { "b" _ }, "a(b)\n"),
        (ast! { " b " }, "a(b)\n"),
    ] {
        assert_eq!(write("t2t", noted(note))?, expected);
    }
    Ok(())
}

#[test]
fn t2t_writer_keeps_note_text_and_markup() -> TestResult {
    assert_rows! { write("t2t")?:
        noted(vec![str("b")]) => "a(b)\n";
        noted(ast! { Emph[_] }) => "a(// //)\n";
        noted(ast! { "b" LineBreak }) => "a(b\\\\)\n";
    }
    Ok(())
}
