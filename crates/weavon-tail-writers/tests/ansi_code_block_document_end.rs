//! Checks that the ANSI writer adds an empty line after a code block that
//! ends the document only when the code itself ends with a line break, as
//! <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> does.

use weavon_ast::{Attr, Block, Inline, Meta, Pandoc};
use weavon_core::{Context, Output, WriterOptions};

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

const CODE: &str = "\u{1b}[22m\u{1b}[23m\u{1b}[31m\u{1b}[49m\u{1b}[24m\u{1b}[29m";
const END: &str = "\u{1b}]8;;\u{1b}\\";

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
    Ok(text.to_string())
}

fn code(text: &str) -> Block {
    Block::CodeBlock(Box::new((Attr::default(), text.into())))
}

fn line(text: &str) -> String {
    format!("{CODE}{text}\u{1b}[0m")
}

#[test]
fn ansi_writer_ends_code_without_line_break_at_document_end_like_pandoc() -> TestResult {
    let x = line("x");
    assert_eq!(write(vec![code("x")])?, format!("    {x}{END}"));
    assert_eq!(
        write(vec![code("x\ny")])?,
        format!("    {x}\n    {}{END}", line("y"))
    );
    assert_eq!(
        write(vec![Block::Para(vec![Inline::Str("a".into())]), code("x")])?,
        format!("a\n\n    {x}{END}")
    );
    assert_eq!(
        write(vec![Block::BulletList(vec![vec![code("x")]])])?,
        format!("• {x}{END}")
    );
    assert_eq!(
        write(vec![Block::Div(Box::new((
            Attr::default(),
            vec![code("x")]
        )))])?,
        format!("    {x}{END}")
    );
    Ok(())
}

#[test]
fn ansi_writer_keeps_empty_line_after_code_ending_with_line_break() -> TestResult {
    assert_eq!(
        write(vec![code("x\n")])?,
        format!("    {}\n\u{1b}[0m{END}", line("x"))
    );
    Ok(())
}
