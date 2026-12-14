//! Checks that the Vimdoc writer keeps the case of a span with the
//! `smallcaps` class, as Pandoc does.

use weavon_ast::{Attr, Block, Inline, Meta, Pandoc};
use weavon_core::{Context, WriterOptions};

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

fn write(blocks: Vec<Block>) -> TestResult<String> {
    let doc = Pandoc {
        meta: Meta::default(),
        blocks,
    };
    let writer = weavon_light::writer("vimdoc").ok_or("Missing writer.")?;
    let output = writer.write(&doc, &WriterOptions::default(), &mut Context::pure())?;
    let mut text = String::from_utf8(output.into_bytes())?;
    if !text.ends_with('\n') {
        text.push('\n');
    }
    Ok(text)
}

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
        assert_eq!(write(vec![Block::Para(vec![inline])])?, "a\n");
    }
    assert_eq!(
        write(vec![Block::Para(vec![span(
            "",
            &["smallcaps"],
            vec![Inline::Emph(vec![str("ab")])]
        )])])?,
        "ab\n"
    );
    Ok(())
}

#[test]
fn vimdoc_writer_keeps_small_caps_inline_text() -> TestResult {
    assert_eq!(
        write(vec![Block::Para(vec![Inline::SmallCaps(vec![str("a")])])])?,
        "a\n"
    );
    Ok(())
}
