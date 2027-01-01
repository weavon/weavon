//! Checks how the Texinfo writer writes a paragraph of only code.

use weavon_ast::{Attr, Block, Inline};

use super::{TestResult, write_body};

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
        assert_eq!(write_body("texinfo", blocks)?, expected);
    }
    Ok(())
}
