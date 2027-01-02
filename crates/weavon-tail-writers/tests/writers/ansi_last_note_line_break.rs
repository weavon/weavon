//! Checks that the ANSI writer ends the output with an extra line break when
//! the last block with text ends with one, as Pandoc does. The writer checks
//! the last note, or the document when it has no notes.

use weavon_ast::{Attr, Block, Inline};

use super::{TestResult, write_visible};

fn str(text: &str) -> Inline {
    Inline::Str(text.into())
}

fn note(blocks: Vec<Block>) -> Inline {
    Inline::Note(blocks)
}

fn code() -> Block {
    Block::CodeBlock(Box::new((Attr::default(), "".into())))
}

const NOTES: &str = "a¹\n\n                          ────────────────────\n\n  1.";
const RULE: &str = "────────────────────";

#[test]
fn ansi_writer_adds_line_break_after_last_note_like_pandoc() -> TestResult {
    let header = || Block::header(1, Attr::default(), vec![str("a")]);
    for blocks in [
        vec![header()],
        ast! { Plain["b" LineBreak] },
        ast! { BlockQuote[Para["q"]] },
    ] {
        let text = write_visible("ansi", vec![Block::Para(vec![str("a"), note(blocks)])])?;
        assert!(text.ends_with('\n'), "{text:?}");
    }
    let text = write_visible(
        "ansi",
        ast! { Para["a" Note[Plain["b"]] "c" Note[HorizontalRule]] },
    )?;
    assert!(text.ends_with('\n'), "{text:?}");
    Ok(())
}

#[test]
fn ansi_writer_adds_no_line_break_after_plain_last_note() -> TestResult {
    let text = write_visible(
        "ansi",
        ast! { Para["a" Note[HorizontalRule]] Para["c" Note[Plain["b"]]] },
    )?;
    assert!(text.ends_with("2. b"), "{text:?}");
    assert!(!text.ends_with('\n'), "{text:?}");
    let text = write_visible("ansi", ast! { Para["a" Note[code()]] })?;
    assert!(!text.ends_with('\n'), "{text:?}");
    Ok(())
}

#[test]
fn ansi_writer_ends_note_at_its_last_block_with_text_like_pandoc() -> TestResult {
    let ruled = format!("{NOTES} \n\n     {RULE}\n");
    for (blocks, expected) in rows! {
        ast! { Div[code()] } => NOTES.to_owned();
        ast! { BulletList[[code()]] } => format!("{NOTES} • ");
        ast! { Figure[code()] } => NOTES.to_owned();
        ast! { HorizontalRule code() } => ruled.clone();
        ast! { Div[HorizontalRule code()] } => ruled.clone();
        ast! { HorizontalRule Div[Para[]] } => ruled;
        ast! { HorizontalRule CodeBlock {"" "python"} "" }
            => format!("{NOTES} \n\n     {RULE}\n\n         ");
    } {
        let text = write_visible("ansi", ast! { Para["a" note(blocks.clone())] })?;
        assert_eq!(text, expected, "{blocks:?}");
    }
    Ok(())
}

#[test]
fn ansi_writer_ends_document_at_its_last_block_with_text_like_pandoc() -> TestResult {
    let para = || Block::Para(vec![str("a")]);
    let ruled = format!("{RULE}\n");
    for (blocks, expected) in rows! {
        vec![para(), code()] => "a".to_owned();
        ast! { para() Div[code()] } => "a".to_owned();
        ast! { HorizontalRule Para[] } => ruled.clone();
        ast! { HorizontalRule Div[] } => ruled.clone();
        ast! { HorizontalRule Para[""] } => ruled.clone();
        ast! { HorizontalRule RawBlock "html" "x" } => ruled;
    } {
        let text = write_visible("ansi", blocks.clone())?;
        assert_eq!(text, expected, "{blocks:?}");
    }
    Ok(())
}
