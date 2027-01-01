//! Checks the empty line that the Texinfo writer keeps after a code block,
//! a list or a rule at the end of a quotation, a float or a div.

use weavon_ast::{Attr, Block, Caption, Inline};

use super::{TestResult, write_body};

fn code(text: &str) -> Block {
    Block::CodeBlock(Box::new((Attr::default(), text.into())))
}

fn para(text: &str) -> Block {
    Block::Para(vec![Inline::Str(text.into())])
}

fn plain(text: &str) -> Block {
    Block::Plain(vec![Inline::Str(text.into())])
}

fn div(blocks: Vec<Block>) -> Block {
    Block::Div(Box::new((Attr::default(), blocks)))
}

fn figure(blocks: Vec<Block>) -> Block {
    Block::Figure(Box::new((Attr::default(), Caption::default(), blocks)))
}

#[test]
fn texinfo_writer_keeps_the_empty_line_after_a_last_code_block_like_pandoc() -> TestResult {
    let verbatim = "@verbatim\nx\n@end verbatim\n";
    let cases = [
        (
            vec![Block::BlockQuote(vec![code("x")])],
            format!("@quotation\n\n{verbatim}\n@end quotation\n"),
        ),
        (
            vec![Block::BlockQuote(vec![para("a"), code("x")])],
            format!("@quotation\na\n\n{verbatim}\n@end quotation\n"),
        ),
        (
            vec![Block::BlockQuote(vec![Block::BulletList(vec![vec![
                plain("a"),
            ]])])],
            "@quotation\n@itemize\n@item\na\n@end itemize\n\n@end quotation\n".into(),
        ),
        (
            vec![figure(vec![code("x")])],
            format!("@float\n\n{verbatim}\n@end float\n"),
        ),
        (
            vec![Block::BulletList(vec![vec![div(vec![code("x")])]])],
            format!("@itemize\n@item\n\n{verbatim}\n@end itemize\n"),
        ),
        (
            vec![div(vec![code("x")]), para("b")],
            format!("{verbatim}\nb\n"),
        ),
        (
            vec![Block::BlockQuote(vec![para("a")])],
            "@quotation\na\n@end quotation\n".into(),
        ),
        (
            vec![Block::BulletList(vec![vec![div(vec![para("a")])]])],
            "@itemize\n@item\na\n@end itemize\n".into(),
        ),
        (vec![div(vec![code("x")])], verbatim.into()),
    ];
    for (blocks, expected) in cases {
        assert_eq!(write_body("texinfo", blocks)?, expected);
    }
    Ok(())
}
