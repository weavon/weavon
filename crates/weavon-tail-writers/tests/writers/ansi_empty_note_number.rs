//! Checks that the ANSI writer ends the number of a note without any text
//! at the period. The expected values are the output of
//! <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->.

use weavon_ast::{Block, Inline};

use super::{TestResult, write};

const END: &str = "\u{1b}[0m\u{1b}]8;;\u{1b}\\\n";

fn str(text: &str) -> Inline {
    Inline::Str(text.into())
}

fn noted(notes: Vec<Vec<Block>>) -> Vec<Block> {
    let mut inlines = vec![str("a")];
    inlines.extend(notes.into_iter().map(Inline::Note));
    vec![Block::Para(inlines)]
}

#[test]
fn a_note_without_text_ends_at_its_number_like_pandoc() -> TestResult {
    let empty_notes = [
        vec![],
        vec![Block::Plain(vec![])],
        vec![Block::Para(vec![])],
        vec![Block::Plain(vec![str("")])],
        vec![Block::Plain(vec![Inline::Emph(vec![])])],
        vec![Block::Div(Box::default())],
    ];
    for note in empty_notes {
        let text = write("ansi", noted(vec![note]))?;
        assert!(text.ends_with(&format!("\n  1.{END}")), "{text:?}");
    }
    let text = write(
        "ansi",
        noted(vec![
            vec![Block::Para(vec![])],
            vec![Block::Para(vec![str("d")])],
        ]),
    )?;
    assert!(
        text.ends_with(&format!("\n  1.\n\n  2. d{END}")),
        "{text:?}"
    );
    Ok(())
}

#[test]
fn a_note_with_text_or_space_keeps_the_space() -> TestResult {
    let text = write("ansi", noted(vec![vec![Block::Para(vec![str("b")])]]))?;
    assert!(text.ends_with(&format!("\n  1. b{END}")), "{text:?}");
    let text = write("ansi", noted(vec![vec![Block::Plain(vec![Inline::Space])]]))?;
    assert!(text.ends_with(&format!("\n  1. {END}")), "{text:?}");
    Ok(())
}
