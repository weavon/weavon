//! Checks that the Vimdoc writer makes a header tag only from an explicit id
//! and pads a header without one to the width a tag would end at.

use weavon_ast::{Attr, Block, Inline};

use super::{TestResult, write};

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
    format!("{title}{}\n", " ".repeat(74 - title.chars().count()))
}

#[test]
fn vimdoc_writer_pads_a_header_without_an_id_like_pandoc() -> TestResult {
    let equals = "=".repeat(72);
    let dashes = "-".repeat(72);
    assert_rows! { write("vimdoc")?:
        vec![header(1, "", "a")] => format!("{equals}\n{}", padded("a"));
        vec![header(1, "", "a b")] => format!("{equals}\n{}", padded("a b"));
        vec![header(2, "", "Hello World")] => format!("{dashes}\n{}", padded("Hello World"));
        vec![header(3, "", "a")] => padded("A");
        vec![header(5, "", "a")] => padded("a");
        vec![header(1, "", "été")] => format!("{equals}\n{}", padded("été"));
        vec![header(1, "", "中文")] => format!("{equals}\n{}", padded("中文"));
        vec![header(1, "", "1")] => format!("{equals}\n{}", padded("1"));
    }
    Ok(())
}

#[test]
fn vimdoc_writer_keeps_the_tag_of_an_explicit_id() -> TestResult {
    let equals = "=".repeat(72);
    assert_rows! { write("vimdoc")?:
        vec![header(1, "x", "a")] => format!("{equals}\na{}*x*\n", " ".repeat(70));
        vec![header(3, "a", "a")] => format!("A{}*a*\n", " ".repeat(70));
    }
    Ok(())
}
