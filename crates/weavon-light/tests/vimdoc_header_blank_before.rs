//! Checks that the Vimdoc writer always puts an empty line above a header,
//! even after a plain block or at the start of a list item, as Pandoc does.

use weavon_ast::{Attr, Block, Inline, Meta, Pandoc};
use weavon_core::{Context, WriterOptions};

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

fn write(blocks: Vec<Block>) -> TestResult<String> {
    let doc = Pandoc {
        meta: Meta::default(),
        blocks,
    };
    let writer = weavon_light::writer("vimdoc").ok_or("Missing writer.")?;
    let output = writer.write(&doc, &WriterOptions::default(), &mut Context::pure())?;
    let mut text = String::from_utf8(output.into_bytes())?;
    if !text.ends_with('\n') {
        text.push('\n');
    }
    Ok(text)
}

fn plain(text: &str) -> Block {
    Block::Plain(vec![Inline::Str(text.into())])
}

fn header(level: i64, title: &str) -> Block {
    Block::header(level, Attr::default(), vec![Inline::Str(title.into())])
}

fn padded(title: &str) -> String {
    format!("{title:<74}")
}

#[test]
fn vimdoc_writer_puts_empty_line_above_header_after_plain_like_pandoc() -> TestResult {
    let rule = "=".repeat(72);
    assert_eq!(
        write(vec![plain("a"), header(1, "b")])?,
        format!("a\n\n{rule}\n{}\n", padded("b"))
    );
    assert_eq!(
        write(vec![plain("a"), header(4, "b")])?,
        format!("a\n\n{}\n", padded("b"))
    );
    assert_eq!(
        write(vec![Block::BlockQuote(vec![plain("a"), header(4, "b")])])?,
        format!("  a\n\n  {}\n", padded("b"))
    );
    assert_eq!(
        write(vec![Block::BulletList(vec![vec![header(1, "a")]])])?,
        format!("- \n\n  {rule}\n  {}\n", padded("a"))
    );
    Ok(())
}

#[test]
fn vimdoc_writer_keeps_header_spacing_elsewhere() -> TestResult {
    assert_eq!(write(vec![header(4, "a")])?, format!("{}\n", padded("a")));
    assert_eq!(
        write(vec![
            Block::Para(vec![Inline::Str("a".into())]),
            header(4, "b")
        ])?,
        format!("a\n\n{}\n", padded("b"))
    );
    assert_eq!(
        write(vec![header(4, "a"), header(4, "b")])?,
        format!("{}\n\n{}\n", padded("a"), padded("b"))
    );
    Ok(())
}
