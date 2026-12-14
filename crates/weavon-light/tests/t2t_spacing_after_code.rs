//! Checks that the txt2tags writer puts one empty line after a code block
//! and two after a div that ends in one, as Pandoc does.

use weavon_ast::{Attr, Block, Inline, Meta, Pandoc};
use weavon_core::{Context, WriterOptions};

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

const CODE: &str = "```\nx\n```\n";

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

fn plain(text: &str) -> Block {
    Block::Plain(vec![Inline::Str(text.into())])
}

fn code() -> Block {
    Block::CodeBlock(Box::new((Attr::default(), "x".into())))
}

fn div(blocks: Vec<Block>) -> Block {
    Block::Div(Box::new((Attr::default(), blocks)))
}

#[test]
fn t2t_writer_puts_one_empty_line_after_code_like_pandoc() -> TestResult {
    let cases = [
        plain("b"),
        Block::header(1, Attr::default(), vec![Inline::Str("b".into())]),
        Block::BulletList(vec![vec![plain("b")]]),
        div(vec![plain("b")]),
    ];
    for block in cases {
        let text = write(vec![code(), block])?;
        assert!(text.starts_with(&format!("{CODE}\n")), "{text:?}");
        assert!(!text.starts_with(&format!("{CODE}\n\n")), "{text:?}");
    }
    Ok(())
}

#[test]
fn t2t_writer_puts_two_empty_lines_after_div_ending_in_code_like_pandoc() -> TestResult {
    assert_eq!(
        write(vec![
            div(vec![code()]),
            Block::Para(vec![Inline::Str("b".into())])
        ])?,
        format!("{CODE}\n\nb\n")
    );
    assert_eq!(
        write(vec![div(vec![code()]), code()])?,
        format!("{CODE}\n\n{CODE}")
    );
    Ok(())
}

#[test]
fn t2t_writer_keeps_spacing_inside_div_and_before_rule() -> TestResult {
    assert_eq!(
        write(vec![div(vec![code(), plain("b")])])?,
        format!("{CODE}\nb\n")
    );
    assert_eq!(
        write(vec![code(), Block::HorizontalRule])?,
        format!("{CODE}\n\n--------------------\n")
    );
    Ok(())
}
