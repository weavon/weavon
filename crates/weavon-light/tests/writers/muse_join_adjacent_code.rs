//! Checks how the Muse writer writes code spans that follow each other.

use weavon_ast::{Attr, Block, Inline};

use super::{TestResult, write};

fn code(text: &str) -> Inline {
    Inline::Code(Box::new((Attr::default(), text.into())))
}

#[test]
fn muse_writer_joins_adjacent_code_spans_like_pandoc() -> TestResult {
    let classed = Inline::Code(Box::new((
        Attr {
            classes: vec!["c".into()],
            ..Attr::default()
        },
        "x".into(),
    )));
    let cases = [
        (vec![code("x"), code("y")], "=xy=\n"),
        (vec![code("x"), code("y"), code("z")], "=xyz=\n"),
        (vec![classed, code("y")], "=xy=\n"),
        (vec![code(""), code("y")], "=y=\n"),
        (vec![code("x"), code("")], "=x=\n"),
        (vec![code("x="), code("y")], "<code>x=y</code>\n"),
        (vec![code(" x"), code("y")], "<code> xy</code>\n"),
        (vec![code("x"), code("y ")], "<code>xy </code>\n"),
        (vec![code("<x>"), code("y")], "=<x>y=\n"),
        (vec![Inline::Emph(vec![code("x"), code("y")])], "*=xy=*\n"),
        (vec![code("x"), Inline::Space, code("y")], "=x= =y=\n"),
        (vec![code("")], "<code></code>\n"),
    ];
    for (xs, expected) in cases {
        assert_eq!(write("muse", vec![Block::Para(xs)])?, expected);
    }
    Ok(())
}
