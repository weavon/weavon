//! Checks that the Vimdoc writer keeps the case of a span with the
//! `smallcaps` class, as Pandoc does.

use weavon_ast::{Attr, Block, Inline};

use super::{TestResult, write};

fn span(id: &str, classes: &[&str], inlines: Vec<Inline>) -> Inline {
    let attr = Attr {
        id: id.into(),
        classes: classes.iter().map(|class| (*class).into()).collect(),
        ..Attr::default()
    };
    Inline::Span(Box::new((attr, inlines)))
}

fn str(text: &str) -> Inline {
    Inline::Str(text.into())
}

#[test]
fn vimdoc_writer_keeps_case_in_smallcaps_span_like_pandoc() -> TestResult {
    let cases = [
        span("", &["smallcaps"], vec![str("a")]),
        span("", &["smallcaps", "x"], vec![str("a")]),
        span("x", &["smallcaps"], vec![str("a")]),
    ];
    for inline in cases {
        assert_eq!(write("vimdoc", vec![Block::Para(vec![inline])])?, "a\n");
    }
    assert_eq!(
        write(
            "vimdoc",
            vec![Block::Para(vec![span(
                "",
                &["smallcaps"],
                vec![Inline::Emph(vec![str("ab")])]
            )])]
        )?,
        "ab\n"
    );
    Ok(())
}

#[test]
fn vimdoc_writer_keeps_small_caps_inline_text() -> TestResult {
    assert_eq!(
        write(
            "vimdoc",
            vec![Block::Para(vec![Inline::SmallCaps(vec![str("a")])])]
        )?,
        "a\n"
    );
    Ok(())
}
