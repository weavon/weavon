//! Checks that the txt2tags writer passes raw HTML inline text through
//! between doubled quotes instead of dropping it.

use weavon_ast::{Block, Format, Inline, Meta, Pandoc, Target};
use weavon_core::{Context, WriterOptions};

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

fn write(blocks: Vec<Block>) -> TestResult<String> {
    let doc = Pandoc {
        meta: Meta::default(),
        blocks,
    };
    let writer = weavon_light::writer("t2t").ok_or("Missing writer.")?;
    let output = writer.write(&doc, &WriterOptions::default(), &mut Context::pure())?;
    let mut text = String::from_utf8(output.into_bytes())?;
    if !text.ends_with('\n') {
        text.push('\n');
    }
    Ok(text)
}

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
        vec![raw("html", "x")],
        Target {
            url: "u".into(),
            title: "".into(),
        },
    )));
    let cases = [
        (vec![raw("html", "x")], "\"\"x\"\""),
        (vec![raw("html", "<b>x</b>")], "\"\"<b>x</b>\"\""),
        (vec![raw("HTML", "x")], "\"\"x\"\""),
        (vec![raw("html", "")], "\"\"\"\""),
        (vec![raw("html", "a--b")], "\"\"a--b\"\""),
        (
            vec![
                Inline::Str("a".into()),
                raw("html", "x"),
                Inline::Str("b".into()),
            ],
            "a\"\"x\"\"b",
        ),
        (vec![Inline::Emph(vec![raw("html", "x")])], "//\"\"x\"\"//"),
        (vec![link], "[\"\"x\"\" u]"),
    ];
    for (inlines, expected) in cases {
        assert_eq!(write(vec![para(inlines)])?, format!("{expected}\n"));
    }
    Ok(())
}

#[test]
fn t2t_writer_still_drops_raw_inline_of_other_formats() -> TestResult {
    for format in ["html5", "xhtml", "latex", "tex"] {
        assert_eq!(write(vec![para(vec![raw(format, "x")])])?, "\n");
    }
    Ok(())
}
