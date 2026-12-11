//! Checks how the Texinfo writer writes a paragraph of only code.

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
    Ok(text
        .strip_prefix("@node Top\n@top Top\n\n")
        .unwrap_or(&text)
        .to_owned())
}

fn code(text: &str) -> Inline {
    Inline::Code(Box::new((Attr::default(), text.into())))
}

#[test]
fn texinfo_writer_writes_a_paragraph_of_only_code_as_an_example_like_pandoc() -> TestResult {
    let para = |xs| vec![Block::Para(xs)];
    let cases = [
        (para(vec![code("x")]), "@example\nx\n@end example\n"),
        (para(vec![code("a`b")]), "@example\na`b\n@end example\n"),
        (
            para(vec![code("a@b{c}")]),
            "@example\na@@b@{c@}\n@end example\n",
        ),
        (
            para(vec![code("a@b"), Inline::LineBreak, code("d")]),
            "@example\na@@b\nd\n@end example\n",
        ),
        (
            para(vec![code("x"), code("y")]),
            "@example\nx\ny\n@end example\n",
        ),
        (
            para(vec![Inline::LineBreak, code("x")]),
            "@example\nx\n@end example\n",
        ),
        (para(vec![code("")]), "@example\n@end example\n"),
        (para(vec![]), "@example\n@end example\n"),
        (
            vec![
                Block::Para(vec![Inline::Str("a".into())]),
                Block::Para(vec![code("x")]),
                Block::Para(vec![Inline::Str("b".into())]),
            ],
            "a\n\n@example\nx\n@end example\n\nb\n",
        ),
        (vec![Block::Plain(vec![code("x")])], "@code{x}\n"),
        (para(vec![code("x"), Inline::Space]), "@code{x}\n"),
    ];
    for (blocks, expected) in cases {
        assert_eq!(write(blocks)?, expected);
    }
    Ok(())
}
