//! Checks that the ANSI writer starts the first block of a list item on the
//! marker line. The expected values are the output of
//! <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact -->.

use weavon_ast::{Attr, Block, Inline, ListAttributes, Meta, Pandoc};
use weavon_core::{Context, Output, WriterOptions};

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

const END: &str = "\u{1b}[0m\u{1b}]8;;\u{1b}\\\n";

const HEADER_A: &str = "\u{1b}[1m\u{1b}[23m\u{1b}[39m\u{1b}[49m\u{1b}[24m\u{1b}[29mA\u{1b}[0m";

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

fn line(text: &str) -> Vec<Inline> {
    vec![Inline::Str(text.into())]
}

fn bullet(blocks: Vec<Block>) -> Block {
    Block::BulletList(vec![blocks])
}

fn ordered(blocks: Vec<Block>) -> Block {
    Block::ordered_list(ListAttributes::default(), vec![blocks])
}

#[test]
fn an_item_starts_its_first_block_on_the_marker_line_like_pandoc() -> TestResult {
    let lines = || Block::LineBlock(vec![line("a"), line("b")]);
    let cases = [
        (
            bullet(vec![Block::header(1, Attr::default(), line("a"))]),
            format!("• {HEADER_A}\n"),
        ),
        (
            bullet(vec![bullet(vec![Block::Plain(line("b"))])]),
            "• • b".to_owned(),
        ),
        (bullet(vec![lines()]), "• a\n  b".to_owned()),
        (
            bullet(vec![Block::Div(Box::new((
                Attr::default(),
                vec![Block::Para(line("a"))],
            )))]),
            "• a".to_owned(),
        ),
        (bullet(vec![]), "• ".to_owned()),
        (ordered(vec![lines()]), "1. a\n   b\n".to_owned()),
        (
            ordered(vec![Block::header(1, Attr::default(), line("a"))]),
            format!("1. {HEADER_A}\n"),
        ),
    ];
    for (block, expected) in cases {
        assert_eq!(write(vec![block])?, format!("{expected}{END}"));
    }
    Ok(())
}

#[test]
fn an_item_starts_a_quote_on_the_next_line_like_pandoc() -> TestResult {
    let quote = Block::BlockQuote(vec![Block::Para(line("a"))]);
    assert_eq!(
        write(vec![bullet(vec![quote])])?,
        format!("• \n  │ a\n{END}")
    );
    Ok(())
}
