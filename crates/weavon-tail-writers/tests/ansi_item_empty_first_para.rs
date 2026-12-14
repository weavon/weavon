//! Checks that the ANSI writer drops empty paragraphs at the start of a list
//! item, as Pandoc does.

use weavon_ast::{Attr, Block, Inline, ListAttributes, Meta, Pandoc};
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

fn plain(text: &str) -> Block {
    Block::Plain(vec![Inline::Str(text.into())])
}

fn bullet(item: Vec<Block>) -> Vec<Block> {
    vec![Block::BulletList(vec![item])]
}

#[test]
fn ansi_writer_drops_empty_first_paragraph_in_item_like_pandoc() -> TestResult {
    let cases = [
        vec![Block::Plain(vec![]), plain("x")],
        vec![Block::Para(vec![]), plain("x")],
        vec![Block::Plain(vec![]), Block::Plain(vec![]), plain("x")],
    ];
    for item in cases {
        assert_eq!(write(bullet(item))?, "• x");
    }
    assert_eq!(
        write(vec![Block::ordered_list(
            ListAttributes::default(),
            vec![vec![Block::Plain(vec![]), plain("x")]]
        )])?,
        "1. x\n"
    );
    Ok(())
}

#[test]
fn ansi_writer_keeps_other_empty_first_blocks_in_item() -> TestResult {
    assert_eq!(write(bullet(vec![Block::Plain(vec![])]))?, "• ");
    assert_eq!(
        write(bullet(vec![Block::Plain(vec![Inline::Space]), plain("x")]))?,
        "• \n\n  x"
    );
    assert_eq!(
        write(bullet(vec![
            Block::header(1, Attr::default(), vec![]),
            plain("x")
        ]))?,
        "• \n\n  x"
    );
    Ok(())
}
