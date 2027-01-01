//! Checks when the Muse writer writes inline math, which becomes emphasis, as
//! an `<em>` tag next to other text.

use weavon_ast::{Attr, Block, Inline, MathType};

use super::{TestResult, write};

fn math(tex: &str) -> Inline {
    Inline::Math(MathType::InlineMath, tex.into())
}

fn s(text: &str) -> Inline {
    Inline::Str(text.into())
}

#[test]
fn muse_writer_writes_math_next_to_a_word_as_a_tag_like_pandoc() -> TestResult {
    let cases = [
        (vec![math("a"), s("b")], "<em>a</em>b\n"),
        (vec![s("b"), math("a")], "b<em>a</em>\n"),
        (vec![s("b"), math("a"), s("c")], "b<em>a</em>c\n"),
        (vec![math("\\alpha"), s("b")], "<em>α</em>b\n"),
        (
            vec![Inline::Math(MathType::DisplayMath, "a".into()), s("b")],
            "<em>a</em>b\n",
        ),
        (
            vec![math("a"), s("*b")],
            "<em>a</em><verbatim>*b</verbatim>\n",
        ),
        (
            vec![
                math("a"),
                Inline::Code(Box::new((Attr::default(), "x".into()))),
            ],
            "*a*<code>x</code>\n",
        ),
        (
            vec![math("a"), Inline::Strong(vec![s("b")])],
            "*a*<strong>b</strong>\n",
        ),
        (vec![math("a"), s(".")], "*a*.\n"),
        (vec![math("a"), Inline::Space, s("b")], "*a* b\n"),
        (vec![math("2"), s("b")], "2b\n"),
        (vec![math("x^2"), s("b")], "*x*<sup>2</sup>b\n"),
    ];
    for (xs, expected) in cases {
        assert_eq!(write("muse", vec![Block::Para(xs)])?, expected);
    }
    Ok(())
}
