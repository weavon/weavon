//! Checks that the ANSI writer keeps display math on the line of the text
//! around it, as Pandoc does.

use weavon_ast::{Block, Inline, MathType, Meta, Pandoc};
use weavon_core::{Context, Output, WriterOptions};

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

fn write(blocks: Vec<Block>) -> TestResult<String> {
    let doc = Pandoc {
        meta: Meta::default(),
        blocks,
    };
    let writer = weavon_tail_writers::writer("ansi").ok_or("Missing writer.")?;
    let Output::Text(text) = writer.write(&doc, &WriterOptions::default(), &mut Context::pure())?
    else {
        return Err("Expected text output.".into());
    };
    // Drop the escape sequences so only the visible text is compared.
    let mut visible = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            visible.push(c);
        } else if chars.next_if_eq(&'[').is_some() {
            for c in chars.by_ref() {
                if c.is_ascii_alphabetic() {
                    break;
                }
            }
        } else if chars.next_if_eq(&']').is_some() {
            while let Some(c) = chars.next() {
                if c == '\u{1b}' {
                    chars.next();
                    break;
                }
            }
        }
    }
    Ok(visible)
}

fn str(text: &str) -> Inline {
    Inline::Str(text.into())
}

fn display(tex: &str) -> Inline {
    Inline::Math(MathType::DisplayMath, tex.into())
}

#[test]
fn ansi_writer_keeps_display_math_in_line_like_pandoc() -> TestResult {
    assert_eq!(
        write(vec![Block::Para(vec![display("a"), str("b")])])?,
        "ab"
    );
    assert_eq!(
        write(vec![Block::Para(vec![
            str("a"),
            Inline::Space,
            display("b"),
            Inline::Space,
            str("c"),
        ])])?,
        "a b c"
    );
    assert_eq!(
        write(vec![Block::BulletList(vec![vec![Block::Plain(vec![
            display("a"),
            str("b"),
        ])]])])?,
        "• ab"
    );
    Ok(())
}

#[test]
fn ansi_writer_keeps_line_break_after_display_math() -> TestResult {
    assert_eq!(write(vec![Block::Para(vec![display("a")])])?, "a");
    assert_eq!(
        write(vec![Block::Para(vec![
            display("a"),
            Inline::LineBreak,
            str("b"),
        ])])?,
        "a\nb"
    );
    Ok(())
}
