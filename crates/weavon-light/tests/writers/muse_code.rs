//! Checks how the Muse writer writes empty inline code.

use weavon_ast::{Attr, Block, Inline};

use super::{TestResult, write};

fn code(text: &str) -> Inline {
    Inline::Code(Box::new((Attr::default(), text.into())))
}

#[test]
fn muse_writer_writes_empty_code_as_a_code_tag_like_pandoc() -> TestResult {
    let s = |text: &str| Inline::Str(text.into());
    let cases = [
        (Block::Para(vec![code("")]), "<code></code>\n"),
        (
            Block::Para(vec![s("a"), code(""), s("b")]),
            "a<code></code>b\n",
        ),
        (
            Block::header(1, Attr::default(), vec![code("")]),
            "* <code></code>\n",
        ),
        (Block::Para(vec![code("x")]), "=x=\n"),
        (Block::Para(vec![code("a=b")]), "<code>a=b</code>\n"),
        (Block::Para(vec![code(" x")]), "<code> x</code>\n"),
    ];
    for (block, expected) in cases {
        assert_eq!(write("muse", vec![block])?, expected);
    }
    Ok(())
}
