//! Checks that the Vimdoc writer puts a breaking space before a footnote
//! reference, which merges with a space before it and goes away at the start
//! of a line, as Pandoc does.

use weavon_ast::{Block, Inline, Meta, Pandoc};
use weavon_core::{Context, WriterOptions};

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

fn write(blocks: Vec<Block>) -> TestResult<String> {
    let doc = Pandoc {
        meta: Meta::default(),
        blocks,
    };
    let writer = weavon_light::writer("vimdoc").ok_or("Missing writer.")?;
    let output = writer.write(&doc, &WriterOptions::default(), &mut Context::pure())?;
    Ok(String::from_utf8(output.into_bytes())?)
}

fn str(text: &str) -> Inline {
    Inline::Str(text.into())
}

fn note(text: &str) -> Inline {
    Inline::Note(vec![Block::Para(vec![str(text)])])
}

fn first_line(blocks: Vec<Block>) -> TestResult<String> {
    let text = write(blocks)?;
    Ok(text.lines().next().unwrap_or_default().to_owned())
}

#[test]
fn vimdoc_writer_drops_or_merges_space_before_note_ref_like_pandoc() -> TestResult {
    let cases = [
        (vec![note("a")], "|footnote1|"),
        (vec![str("x"), Inline::Space, note("a")], "x |footnote1|"),
        (
            vec![str("x"), Inline::SoftBreak, note("a")],
            "x |footnote1|",
        ),
        (vec![Inline::Emph(vec![note("a")])], "|footnote1|"),
        (vec![note("a"), note("b")], "|footnote1| |footnote2|"),
    ];
    for (inlines, expected) in cases {
        assert_eq!(first_line(vec![Block::Para(inlines)])?, expected);
    }
    assert_eq!(
        first_line(vec![Block::Plain(vec![note("a")])])?,
        "|footnote1|"
    );
    let text = write(vec![Block::Para(vec![
        str("x"),
        Inline::LineBreak,
        note("a"),
    ])])?;
    assert!(text.starts_with("x\n|footnote1|\n"), "{text:?}");
    Ok(())
}

#[test]
fn vimdoc_writer_keeps_space_between_text_and_note_ref() -> TestResult {
    assert_eq!(
        first_line(vec![Block::Para(vec![str("x"), note("a")])])?,
        "x |footnote1|"
    );
    assert_eq!(
        first_line(vec![Block::Para(vec![str("("), note("a")])])?,
        "( |footnote1|"
    );
    Ok(())
}
