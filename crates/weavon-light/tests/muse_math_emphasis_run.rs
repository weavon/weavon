//! Checks that the Muse writer joins math written as one emphasis with the
//! emphasis next to it, and treats other math as a word.

use weavon_ast::{Block, Inline, Meta, Pandoc};
use weavon_core::{Context, WriterOptions};

include!("../../weavon-native/tests/shared/table.rs");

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

#[test]
fn muse_writer_joins_math_with_the_emphasis_next_to_it_like_pandoc() -> TestResult {
    assert_rows! { write?:
        ast! { Math InlineMath "a" Emph["b"] } => "*ab*\n";
        ast! { Emph["b"] Math InlineMath "a" } => "*ba*\n";
        ast! { Math InlineMath "a" Math InlineMath "b" } => "*ab*\n";
        ast! { Math InlineMath "a" Math InlineMath "b" Math InlineMath "c" } => "*abc*\n";
        ast! { Math InlineMath "a" Emph["b"] "c" } => "<em>ab</em>c\n";
        ast! { "c" Math InlineMath "a" Emph["b"] } => "c<em>ab</em>\n";
        ast! { Math InlineMath "\\alpha" Emph["b"] } => "*αb*\n";
        ast! { Math InlineMath "a" Emph[_ "b"] } => "*a b*\n";
    }
    Ok(())
}

#[test]
fn muse_writer_treats_math_without_emphasis_as_a_word_like_pandoc() -> TestResult {
    assert_rows! { write?:
        ast! { Math InlineMath "2" Emph["b"] } => "2<em>b</em>\n";
        ast! { Math InlineMath "a" Math InlineMath "2" } => "<em>a</em>2\n";
        ast! { Math InlineMath "a" _ Emph["b"] } => "*a* *b*\n";
    }
    Ok(())
}

#[test]
fn muse_writer_warns_once_for_each_math_it_cannot_convert_like_pandoc() -> TestResult {
    let warning =
        |tex: &str| format!("[WARNING] Could not convert TeX math {tex}, rendering as TeX:");
    assert_rows! { write_with_warnings?:
        ast! { Emph["a"] Math InlineMath "\\badmacro{x}" }
            => ("*a*$\\badmacro{x}$\n".to_owned(), vec![warning("\\badmacro{x}")]);
    }
    let inlines = ast! { Emph["a" _ Math InlineMath "\\bada{x}"] Math InlineMath "\\badb{x}" };
    assert_eq!(
        write_with_warnings(inlines)?,
        (
            "*a $\\bada{x}$*$\\badb{x}$\n".to_owned(),
            vec![warning("\\badb{x}"), warning("\\bada{x}")]
        )
    );
    Ok(())
}
