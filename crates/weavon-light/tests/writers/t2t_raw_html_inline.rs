//! Checks that the txt2tags writer passes raw HTML inline text through
//! between doubled quotes instead of dropping it.

use weavon_ast::{Block, Format, Inline, Target};

use super::{TestResult, write};

fn raw(format: &str, text: &str) -> Inline {
    Inline::RawInline(Box::new((Format(format.into()), text.into())))
}

fn para(inlines: Vec<Inline>) -> Block {
    Block::Para(inlines)
}

#[test]
fn t2t_writer_quotes_raw_html_inline_like_pandoc() -> TestResult {
    let link = Inline::Link(Box::new((
        Default::default(),
        ast! { RawInline "html" "x" },
        Target {
            url: "u".into(),
            title: "".into(),
        },
    )));
    for (inlines, expected) in rows! {
        ast! { RawInline "html" "x" } => "\"\"x\"\"";
        ast! { RawInline "html" "<b>x</b>" } => "\"\"<b>x</b>\"\"";
        ast! { RawInline "HTML" "x" } => "\"\"x\"\"";
        ast! { RawInline "html" "" } => "\"\"\"\"";
        ast! { RawInline "html" "a--b" } => "\"\"a--b\"\"";
        ast! { "a" RawInline "html" "x" "b" } => "a\"\"x\"\"b";
        ast! { Emph[RawInline "html" "x"] } => "//\"\"x\"\"//";
        vec![link] => "[\"\"x\"\" u]";
    } {
        assert_eq!(write("t2t", vec![para(inlines)])?, format!("{expected}\n"));
    }
    Ok(())
}

#[test]
fn t2t_writer_still_drops_raw_inline_of_other_formats() -> TestResult {
    for format in ["html5", "xhtml", "latex", "tex"] {
        assert_eq!(write("t2t", vec![para(vec![raw(format, "x")])])?, "\n");
    }
    Ok(())
}
