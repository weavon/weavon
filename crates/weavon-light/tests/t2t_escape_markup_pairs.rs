//! Checks that the txt2tags writer wraps each doubled markup pair in a word
//! in `%%`, so the text does not read back as emphasis, strikeout or code.

use weavon_ast::{Block, Inline, Meta, Pandoc};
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

fn para(inlines: Vec<Inline>) -> Block {
    Block::Para(inlines)
}

fn str(text: &str) -> Inline {
    Inline::Str(text.into())
}

#[test]
fn t2t_writer_escapes_doubled_markup_pairs_like_pandoc() -> TestResult {
    let cases = [
        ("--", "%%--%%"),
        ("---", "%%--%%-"),
        ("-----", "%%--%%%%--%%-"),
        ("a--b", "a%%--%%b"),
        ("**", "%%**%%"),
        ("a//b", "a%%//%%b"),
        ("___", "%%__%%_"),
        ("a``b", "a%%``%%b"),
        ("%%--%%", "%%%%--%%%%"),
    ];
    for (text, expected) in cases {
        assert_eq!(write(vec![para(vec![str(text)])])?, format!("{expected}\n"));
    }
    assert_eq!(
        write(vec![para(vec![Inline::Emph(vec![str("--")])])])?,
        "//%%--%%//\n"
    );
    assert_eq!(
        write(vec![Block::BulletList(vec![vec![Block::Plain(vec![
            str("--")
        ])]])])?,
        "- %%--%%\n"
    );
    Ok(())
}

#[test]
fn t2t_writer_leaves_single_and_split_markup_characters_alone() -> TestResult {
    let cases = [
        (vec![str("-")], "-"),
        (vec![str("a-b")], "a-b"),
        (vec![str("-"), str("-")], "--"),
        (vec![str("a/"), str("/b")], "a//b"),
        (vec![str("==")], "=="),
        (vec![str("a%%b")], "a%%b"),
    ];
    for (inlines, expected) in cases {
        assert_eq!(write(vec![para(inlines)])?, format!("{expected}\n"));
    }
    Ok(())
}
