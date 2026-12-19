//! Checks that the Vimdoc writer makes a header tag only from an explicit id
//! and pads a header without one to the width a tag would end at.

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

fn header(level: i64, id: &str, text: &str) -> Block {
    let attr = Attr {
        id: id.into(),
        ..Attr::default()
    };
    let mut inlines = Vec::new();
    for (index, word) in text.split(' ').enumerate() {
        if index > 0 {
            inlines.push(Inline::Space);
        }
        inlines.push(Inline::Str(word.into()));
    }
    Block::header(level, attr, inlines)
}

fn padded(title: &str) -> String {
    format!(
        "{title}{}\n",
        " ".repeat(74 - weavon_layout::real_length(title))
    )
}

#[test]
fn vimdoc_writer_pads_a_header_without_an_id_like_pandoc() -> TestResult {
    let equals = "=".repeat(72);
    let dashes = "-".repeat(72);
    let cases = [
        (header(1, "", "a"), format!("{equals}\n{}", padded("a"))),
        (header(1, "", "a b"), format!("{equals}\n{}", padded("a b"))),
        (
            header(2, "", "Hello World"),
            format!("{dashes}\n{}", padded("Hello World")),
        ),
        (header(3, "", "a"), padded("A")),
        (header(5, "", "a"), padded("a")),
        (header(1, "", "été"), format!("{equals}\n{}", padded("été"))),
        (
            header(1, "", "中文"),
            format!("{equals}\n{}", padded("中文")),
        ),
        (header(1, "", "1"), format!("{equals}\n{}", padded("1"))),
    ];
    for (block, expected) in cases {
        assert_eq!(write(vec![block])?, expected);
    }
    Ok(())
}

#[test]
fn vimdoc_writer_keeps_the_tag_of_an_explicit_id() -> TestResult {
    let equals = "=".repeat(72);
    let cases = [
        (
            header(1, "x", "a"),
            format!("{equals}\na{}*x*\n", " ".repeat(70)),
        ),
        (header(3, "a", "a"), format!("A{}*a*\n", " ".repeat(70))),
    ];
    for (block, expected) in cases {
        assert_eq!(write(vec![block])?, expected);
    }
    Ok(())
}
