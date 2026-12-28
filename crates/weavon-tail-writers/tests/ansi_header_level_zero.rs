//! Checks that the ANSI writer styles a header of level zero or below in
//! italics. The expected values are the output of
//! <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->.

use weavon_ast::{Attr, Block, Inline, Meta, Pandoc};
use weavon_core::{Context, Output, WriterOptions};

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

const END: &str = "\u{1b}[0m\u{1b}]8;;\u{1b}\\\n";

const BOLD: &str = "\u{1b}[1m\u{1b}[23m\u{1b}[39m\u{1b}[49m\u{1b}[24m\u{1b}[29m";

const ITALIC: &str = "\u{1b}[22m\u{1b}[3m\u{1b}[39m\u{1b}[49m\u{1b}[24m\u{1b}[29m";

const RESET: &str = "\u{1b}[0m";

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
    Ok(format!("{text}\n"))
}

fn header(level: i64) -> Block {
    Block::header(level, Attr::default(), vec![Inline::Str("a".into())])
}

#[test]
fn a_header_below_level_one_is_italic_like_pandoc() -> TestResult {
    for level in [0, -1, -5] {
        assert_eq!(
            write(vec![header(level)])?,
            format!("{ITALIC}a{RESET}\n{END}")
        );
    }
    Ok(())
}

#[test]
fn headers_of_level_one_and_up_keep_their_style() -> TestResult {
    assert_eq!(write(vec![header(1)])?, format!("{BOLD}A{RESET}\n{END}"));
    assert_eq!(write(vec![header(2)])?, format!("{BOLD}a{RESET}\n{END}"));
    assert_eq!(write(vec![header(3)])?, format!("{ITALIC}a{RESET}\n{END}"));
    Ok(())
}
