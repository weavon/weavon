//! Checks how the ANSI writer writes the empty lines of a line block. The
//! expected values are the output of <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->.

use weavon_ast::{Block, Inline};

use super::{TestResult, write};

const END: &str = "\u{1b}[0m\u{1b}]8;;\u{1b}\\\n";

fn line(text: &str) -> Vec<Inline> {
    vec![Inline::Str(text.into())]
}

fn para(text: &str) -> Block {
    Block::Para(line(text))
}

#[test]
fn an_empty_line_of_a_line_block_is_a_blank_line_like_pandoc() -> TestResult {
    let lines = Block::LineBlock;
    let cases = [
        (
            vec![lines(vec![line("A"), vec![], line("B")]), para("P")],
            "A\n\nB\n\nP",
        ),
        (
            vec![lines(vec![line("A"), vec![], vec![], line("B")]), para("P")],
            "A\n\nB\n\nP",
        ),
        (
            vec![lines(vec![line("A"), vec![], line("B"), vec![]]), para("P")],
            "A\n\nB\n\nP",
        ),
        (
            vec![
                Block::BlockQuote(vec![lines(vec![line("A"), vec![], line("B")])]),
                para("P"),
            ],
            "│ A\n│\n│ B\n\nP",
        ),
        (
            vec![lines(vec![line("A"), vec![Inline::Space], line("B")])],
            "A\nB",
        ),
    ];
    for (blocks, expected) in cases {
        assert_eq!(write("ansi", blocks)?, format!("{expected}{END}"));
    }
    Ok(())
}

#[test]
fn a_last_empty_line_ends_the_document_with_a_line_break_like_pandoc() -> TestResult {
    let lines = Block::LineBlock;
    let cases = [
        (vec![lines(vec![line("A"), vec![]])], "A\n"),
        (vec![lines(vec![line("A"), vec![], vec![]])], "A\n"),
        (vec![para("P"), lines(vec![vec![]])], "P\n"),
        (vec![lines(vec![vec![]])], ""),
    ];
    for (blocks, expected) in cases {
        assert_eq!(write("ansi", blocks)?, format!("{expected}{END}"));
    }
    Ok(())
}
