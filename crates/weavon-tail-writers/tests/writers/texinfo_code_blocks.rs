//! Checks the lines that the Texinfo writer writes at the end of a code block.

use weavon_ast::{Attr, Block, Inline};

use super::{TestResult, write_body};

fn code(text: &str) -> Block {
    Block::CodeBlock(Box::new((Attr::default(), text.into())))
}

#[test]
fn texinfo_writer_writes_no_extra_line_at_the_end_of_a_code_block_like_pandoc() -> TestResult {
    let para = |text: &str| Block::Para(vec![Inline::Str(text.into())]);
    let cases = [
        (vec![code("")], "@verbatim\n@end verbatim\n"),
        (vec![code("\n")], "@verbatim\n@end verbatim\n"),
        (vec![code("\n\n")], "@verbatim\n\n@end verbatim\n"),
        (vec![code("\n\n\n")], "@verbatim\n\n\n@end verbatim\n"),
        (vec![code("x\n\n")], "@verbatim\nx\n@end verbatim\n"),
        (vec![code("x\n\n\n")], "@verbatim\nx\n\n@end verbatim\n"),
        (
            vec![para("a"), code(""), para("b")],
            "a\n\n@verbatim\n@end verbatim\n\nb\n",
        ),
        (vec![code("x")], "@verbatim\nx\n@end verbatim\n"),
        (vec![code("x\n")], "@verbatim\nx\n@end verbatim\n"),
        (vec![code("\nx")], "@verbatim\n\nx\n@end verbatim\n"),
        (vec![code("a\n\nb")], "@verbatim\na\n\nb\n@end verbatim\n"),
        (vec![code(" \n")], "@verbatim\n \n@end verbatim\n"),
    ];
    for (blocks, expected) in cases {
        assert_eq!(write_body("texinfo", blocks)?, expected);
    }
    Ok(())
}
