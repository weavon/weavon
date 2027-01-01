//! Checks the empty line that the Texinfo writer writes before a code block.

use weavon_ast::{Attr, Block, Inline};

use super::{TestResult, write_body};

fn code(text: &str) -> Block {
    Block::CodeBlock(Box::new((Attr::default(), text.into())))
}

#[test]
fn texinfo_writer_writes_an_empty_line_before_a_code_block_like_pandoc() -> TestResult {
    let plain = |text: &str| Block::Plain(vec![Inline::Str(text.into())]);
    let para = |text: &str| Block::Para(vec![Inline::Str(text.into())]);
    let cases = [
        (
            vec![Block::BulletList(vec![vec![code("x")]])],
            "@itemize\n@item\n\n@verbatim\nx\n@end verbatim\n\n@end itemize\n",
        ),
        (
            vec![Block::BulletList(vec![vec![plain("a"), code("x")]])],
            "@itemize\n@item\na\n\n@verbatim\nx\n@end verbatim\n\n@end itemize\n",
        ),
        (
            vec![Block::BulletList(vec![vec![code("x"), para("a")]])],
            "@itemize\n@item\n\n@verbatim\nx\n@end verbatim\n\na\n\n@end itemize\n",
        ),
        (
            vec![Block::BulletList(vec![vec![code("x")], vec![plain("b")]])],
            "@itemize\n@item\n\n@verbatim\nx\n@end verbatim\n\n@item\nb\n@end itemize\n",
        ),
        (
            vec![Block::BlockQuote(vec![code("x"), para("a")])],
            "@quotation\n\n@verbatim\nx\n@end verbatim\n\na\n@end quotation\n",
        ),
        (vec![code("x")], "@verbatim\nx\n@end verbatim\n"),
        (
            vec![para("a"), code("x")],
            "a\n\n@verbatim\nx\n@end verbatim\n",
        ),
        (
            vec![plain("a"), code("x")],
            "a\n\n@verbatim\nx\n@end verbatim\n",
        ),
        (
            vec![
                Block::LineBlock(vec![vec![Inline::Str("a".into())]]),
                code("x"),
            ],
            "a\n\n@verbatim\nx\n@end verbatim\n",
        ),
    ];
    for (blocks, expected) in cases {
        assert_eq!(write_body("texinfo", blocks)?, expected);
    }
    Ok(())
}
