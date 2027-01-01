//! Checks that the txt2tags writer drops white space at either end of an
//! inline note, as Pandoc does.

use weavon_ast::{Block, Inline};

use super::{TestResult, write};

fn str(text: &str) -> Inline {
    Inline::Str(text.into())
}

fn noted(note: Vec<Inline>) -> Vec<Block> {
    vec![Block::Para(vec![
        str("a"),
        Inline::Note(vec![Block::Plain(note)]),
    ])]
}

#[test]
fn t2t_writer_trims_white_space_in_note_like_pandoc() -> TestResult {
    let cases = [
        (vec![Inline::Space], "a()\n"),
        (vec![Inline::SoftBreak], "a()\n"),
        (vec![str(" ")], "a()\n"),
        (vec![str("\t")], "a()\n"),
        (vec![Inline::Space, Inline::Space], "a()\n"),
        (vec![Inline::Space, str("b")], "a(b)\n"),
        (vec![str("b"), Inline::Space], "a(b)\n"),
        (vec![str(" b ")], "a(b)\n"),
    ];
    for (note, expected) in cases {
        assert_eq!(write("t2t", noted(note))?, expected);
    }
    Ok(())
}

#[test]
fn t2t_writer_keeps_note_text_and_markup() -> TestResult {
    assert_eq!(write("t2t", noted(vec![str("b")]))?, "a(b)\n");
    assert_eq!(
        write("t2t", noted(vec![Inline::Emph(vec![Inline::Space])]))?,
        "a(// //)\n"
    );
    assert_eq!(
        write("t2t", noted(vec![str("b"), Inline::LineBreak]))?,
        "a(b\\\\)\n"
    );
    Ok(())
}
