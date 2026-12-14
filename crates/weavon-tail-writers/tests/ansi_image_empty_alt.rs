//! Checks that the ANSI writer writes an inline image without alt text as
//! `[image: ]`, as Pandoc does.

use weavon_ast::{Attr, Block, Caption, Inline, Meta, Pandoc, Target};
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

fn image(alt: Vec<Inline>) -> Inline {
    Inline::image(Attr::default(), alt, Target::new("u", ""))
}

#[test]
fn ansi_writer_writes_empty_image_alt_like_pandoc() -> TestResult {
    assert_eq!(write(vec![Block::Para(vec![image(vec![])])])?, "[image: ]");
    assert_eq!(
        write(vec![Block::Para(vec![
            Inline::Str("a".into()),
            Inline::Space,
            image(vec![]),
        ])])?,
        "a [image: ]"
    );
    Ok(())
}

#[test]
fn ansi_writer_keeps_image_alt_and_figure_placeholder() -> TestResult {
    assert_eq!(
        write(vec![Block::Para(vec![image(vec![Inline::Str(
            "x".into()
        )])])])?,
        "[image: x]"
    );
    let figure = Block::figure(
        Attr::default(),
        Caption::default(),
        vec![Block::Plain(vec![image(vec![])])],
    );
    assert_eq!(write(vec![figure])?, "[image]");
    Ok(())
}
