//! Checks the line break that the Texinfo writer writes before a header
//! below level 4.

use weavon_ast::{Attr, Block, Inline, Meta, Pandoc};
use weavon_core::{Context, Output, WriterOptions};

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

fn write(blocks: Vec<Block>) -> TestResult<String> {
    let doc = Pandoc {
        meta: Meta::default(),
        blocks,
    };
    let writer = weavon_tail_writers::writer("texinfo").ok_or("Missing writer.")?;
    let Output::Text(mut text) =
        writer.write(&doc, &WriterOptions::default(), &mut Context::pure())?
    else {
        return Err("Expected text output.".into());
    };
    if !text.ends_with('\n') {
        text.push('\n');
    }
    let text = text.to_string();
    let body = text
        .strip_prefix("@node Top\n@top Top\n")
        .ok_or("Missing top node.")?;
    Ok(body.strip_prefix('\n').unwrap_or(body).to_string())
}

fn header(level: i64, text: &str) -> Block {
    let items = if text.is_empty() {
        Vec::new()
    } else {
        vec![Inline::Str(text.into())]
    };
    Block::header(level, Attr::default(), items)
}

fn para(text: &str) -> Block {
    Block::Para(vec![Inline::Str(text.into())])
}

fn div(blocks: Vec<Block>) -> Block {
    Block::Div(Box::new((Attr::default(), blocks)))
}

#[test]
fn texinfo_writer_starts_a_deep_header_on_the_next_line_like_pandoc() -> TestResult {
    let cases = [
        (vec![para("a"), header(5, "b")], "a\nb\n"),
        (vec![para("a"), header(7, "b"), para("c")], "a\nb\nc\n"),
        (vec![para("a"), header(5, "b"), header(5, "c")], "a\nb\nc\n"),
        (
            vec![
                header(5, "b"),
                para("c"),
                header(6, "d"),
                para("e"),
                header(5, "f"),
            ],
            "b\nc\nd\ne\nf\n",
        ),
        (
            vec![para("a"), header(7, "")],
            "a\n@example\n@end example\n",
        ),
        (
            vec![Block::BlockQuote(vec![para("a")]), header(5, "b")],
            "@quotation\na\n@end quotation\nb\n",
        ),
        (vec![div(vec![para("a")]), header(5, "b")], "a\nb\n"),
        (
            vec![
                para("a"),
                header(5, "b"),
                Block::CodeBlock(Box::new((Attr::default(), "x".into()))),
            ],
            "a\nb\n\n@verbatim\nx\n@end verbatim\n",
        ),
        (vec![para("a"), div(vec![header(5, "b")])], "a\n\nb\n"),
        (vec![para("a"), para("b")], "a\n\nb\n"),
        (
            vec![para("a"), header(2, "b")],
            "a\n\n@node b\n@section b\n",
        ),
    ];
    for (blocks, expected) in cases {
        assert_eq!(write(blocks)?, expected);
    }
    Ok(())
}
