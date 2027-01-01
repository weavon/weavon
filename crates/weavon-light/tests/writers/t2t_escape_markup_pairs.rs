//! Checks that the txt2tags writer wraps each doubled markup pair in a word
//! in `%%`, so the text does not read back as emphasis, strikeout or code.

use weavon_ast::{Block, Inline};

use super::{TestResult, write};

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
        assert_eq!(
            write("t2t", vec![para(vec![str(text)])])?,
            format!("{expected}\n")
        );
    }
    assert_eq!(
        write("t2t", vec![para(vec![Inline::Emph(vec![str("--")])])])?,
        "//%%--%%//\n"
    );
    assert_eq!(
        write(
            "t2t",
            vec![Block::BulletList(vec![vec![Block::Plain(vec![str("--")])]])]
        )?,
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
        assert_eq!(write("t2t", vec![para(inlines)])?, format!("{expected}\n"));
    }
    Ok(())
}
