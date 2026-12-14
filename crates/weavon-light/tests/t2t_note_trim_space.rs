//! Checks that the txt2tags writer drops white space at either end of an
//! inline note, as Pandoc does.

use weavon_ast::{Block, Inline, Meta, Pandoc};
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
        assert_eq!(write(noted(note))?, expected);
    }
    Ok(())
}

#[test]
fn t2t_writer_keeps_note_text_and_markup() -> TestResult {
    assert_eq!(write(noted(vec![str("b")]))?, "a(b)\n");
    assert_eq!(
        write(noted(vec![Inline::Emph(vec![Inline::Space])]))?,
        "a(// //)\n"
    );
    assert_eq!(
        write(noted(vec![str("b"), Inline::LineBreak]))?,
        "a(b\\\\)\n"
    );
    Ok(())
}
