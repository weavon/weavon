//! Checks how the Texinfo writer writes a header below level 4 that is empty
//! or holds only code.

use weavon_ast::{Attr, Block, Inline};

use super::{TestResult, write_body};

fn header(level: i64, items: Vec<Inline>) -> Block {
    Block::header(level, Attr::default(), items)
}

fn para(text: &str) -> Block {
    Block::Para(vec![Inline::Str(text.into())])
}

#[test]
fn texinfo_writer_writes_an_empty_deep_header_as_an_example_like_pandoc() -> TestResult {
    let empty = "@example\n@end example\n";
    let code = Inline::Code(Box::new((Attr::default(), "x".into())));
    let cases = [
        (vec![header(7, vec![])], empty.to_string()),
        (vec![header(5, vec![])], empty.into()),
        (vec![header(7, vec![]), para("b")], format!("{empty}b\n")),
        (
            vec![header(7, vec![code])],
            "@example\nx\n@end example\n".into(),
        ),
        (vec![header(7, vec![Inline::LineBreak])], empty.into()),
        (
            vec![Block::BlockQuote(vec![header(7, vec![])])],
            format!("@quotation\n{empty}@end quotation\n"),
        ),
        (
            vec![Block::BulletList(vec![vec![header(7, vec![])]])],
            format!("@itemize\n@item\n{empty}@end itemize\n"),
        ),
        (vec![header(7, vec![Inline::Str("a".into())])], "a\n".into()),
    ];
    for (blocks, expected) in cases {
        assert_eq!(write_body("texinfo", blocks)?, expected);
    }
    Ok(())
}
