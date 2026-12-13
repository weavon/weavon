//! Checks that the Muse writer joins math written as one emphasis with the
//! emphasis next to it, and treats other math as a word.

use weavon_ast::{Block, Inline, MathType, Meta, Pandoc};
use weavon_core::{Context, WriterOptions};

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

fn write(inlines: Vec<Inline>) -> TestResult<String> {
    Ok(write_with_warnings(inlines)?.0)
}

/// Returns the output and the first line of each warning.
fn write_with_warnings(inlines: Vec<Inline>) -> TestResult<(String, Vec<String>)> {
    let doc = Pandoc {
        meta: Meta::default(),
        blocks: vec![Block::Para(inlines)],
    };
    let writer = weavon_light::writer("muse").ok_or("Missing writer.")?;
    let mut context = Context::pure();
    let output = writer.write(&doc, &WriterOptions::default(), &mut context)?;
    let mut text = String::from_utf8(output.into_bytes())?;
    if !text.ends_with('\n') {
        text.push('\n');
    }
    let warnings = context
        .log()
        .iter()
        .filter_map(|message| message.render().lines().next().map(str::to_owned))
        .collect();
    Ok((text, warnings))
}

fn s(text: &str) -> Inline {
    Inline::Str(text.into())
}

fn math(tex: &str) -> Inline {
    Inline::Math(MathType::InlineMath, tex.into())
}

fn emph(text: &str) -> Inline {
    Inline::Emph(vec![s(text)])
}

#[test]
fn muse_writer_joins_math_with_the_emphasis_next_to_it_like_pandoc() -> TestResult {
    let cases = [
        (vec![math("a"), emph("b")], "*ab*\n"),
        (vec![emph("b"), math("a")], "*ba*\n"),
        (vec![math("a"), math("b")], "*ab*\n"),
        (vec![math("a"), math("b"), math("c")], "*abc*\n"),
        (vec![math("a"), emph("b"), s("c")], "<em>ab</em>c\n"),
        (vec![s("c"), math("a"), emph("b")], "c<em>ab</em>\n"),
        (vec![math("\\alpha"), emph("b")], "*αb*\n"),
        (
            vec![math("a"), Inline::Emph(vec![Inline::Space, s("b")])],
            "*a b*\n",
        ),
    ];
    for (inlines, expected) in cases {
        assert_eq!(write(inlines)?, expected);
    }
    Ok(())
}

#[test]
fn muse_writer_treats_math_without_emphasis_as_a_word_like_pandoc() -> TestResult {
    let cases = [
        (vec![math("2"), emph("b")], "2<em>b</em>\n"),
        (vec![math("a"), math("2")], "<em>a</em>2\n"),
        (vec![math("a"), Inline::Space, emph("b")], "*a* *b*\n"),
    ];
    for (inlines, expected) in cases {
        assert_eq!(write(inlines)?, expected);
    }
    Ok(())
}

#[test]
fn muse_writer_warns_once_for_each_math_it_cannot_convert_like_pandoc() -> TestResult {
    let warning =
        |tex: &str| format!("[WARNING] Could not convert TeX math {tex}, rendering as TeX:");
    assert_eq!(
        write_with_warnings(vec![emph("a"), math("\\badmacro{x}")])?,
        (
            "*a*$\\badmacro{x}$\n".to_owned(),
            vec![warning("\\badmacro{x}")]
        )
    );
    let inlines = vec![
        Inline::Emph(vec![s("a"), Inline::Space, math("\\bada{x}")]),
        math("\\badb{x}"),
    ];
    assert_eq!(
        write_with_warnings(inlines)?,
        (
            "*a $\\bada{x}$*$\\badb{x}$\n".to_owned(),
            vec![warning("\\badb{x}"), warning("\\bada{x}")]
        )
    );
    Ok(())
}
