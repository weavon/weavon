//! Checks how the Texinfo writer writes a line block of only code.

use weavon_ast::{Attr, Block, Inline};

use super::{TestResult, write_body};

fn code(text: &str) -> Inline {
    Inline::Code(Box::new((Attr::default(), text.into())))
}

#[test]
fn texinfo_writer_writes_a_line_block_of_only_code_as_an_example_like_pandoc() -> TestResult {
    let lines = |lines: Vec<Vec<Inline>>| Block::LineBlock(lines);
    let s = |text: &str| Inline::Str(text.into());
    let cases = [
        (vec![lines(vec![vec![]])], "@example\n@end example\n"),
        (
            vec![lines(vec![vec![], vec![]])],
            "@example\n@end example\n",
        ),
        (
            vec![lines(vec![vec![code("x")]])],
            "@example\nx\n@end example\n",
        ),
        (
            vec![lines(vec![vec![code("x")], vec![code("y")]])],
            "@example\nx\ny\n@end example\n",
        ),
        (
            vec![lines(vec![vec![code("x"), code("y")]])],
            "@example\nx\ny\n@end example\n",
        ),
        (
            vec![lines(vec![vec![code("a@b")]])],
            "@example\na@@b\n@end example\n",
        ),
        (
            vec![lines(vec![vec![code("")]])],
            "@example\n@end example\n",
        ),
        (
            vec![lines(vec![vec![], vec![code("x")]])],
            "@example\nx\n@end example\n",
        ),
        (
            vec![
                Block::Para(vec![s("a")]),
                lines(vec![vec![]]),
                Block::Para(vec![s("b")]),
            ],
            "a\n\n@example\n@end example\nb\n",
        ),
        (
            vec![Block::BlockQuote(vec![lines(vec![vec![code("x")]])])],
            "@quotation\n@example\nx\n@end example\n@end quotation\n",
        ),
        (vec![lines(vec![vec![s("a")], vec![s("b")]])], "a@*\nb\n"),
        (vec![lines(vec![vec![code("x"), s("a")]])], "@code{x}a\n"),
        (vec![lines(vec![vec![s("a")], vec![]])], "a@*\n"),
    ];
    for (blocks, expected) in cases {
        assert_eq!(write_body("texinfo", blocks)?, expected);
    }
    Ok(())
}
