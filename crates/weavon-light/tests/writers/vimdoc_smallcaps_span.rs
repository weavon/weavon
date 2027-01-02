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

#[test]
fn vimdoc_writer_keeps_case_in_smallcaps_span_like_pandoc() -> TestResult {
    for inline in [
        span("", &["smallcaps"], ast! { "a" }),
        span("", &["smallcaps", "x"], ast! { "a" }),
        span("x", &["smallcaps"], ast! { "a" }),
    ] {
        assert_eq!(write("vimdoc", vec![Block::Para(vec![inline])])?, "a\n");
    }
    assert_rows! { write("vimdoc")?:
        ast! { Para[span("", &["smallcaps"], ast! { Emph["ab"] })] } => "ab\n";
    }
    Ok(())
}

#[test]
fn vimdoc_writer_keeps_small_caps_inline_text() -> TestResult {
    assert_rows! { write("vimdoc")?: ast! { Para[SmallCaps["a"]] } => "a\n"; }
    Ok(())
}
