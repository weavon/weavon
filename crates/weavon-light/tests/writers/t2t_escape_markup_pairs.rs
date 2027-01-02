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
    for (text, expected) in [
        ("--", "%%--%%"),
        ("---", "%%--%%-"),
        ("-----", "%%--%%%%--%%-"),
        ("a--b", "a%%--%%b"),
        ("**", "%%**%%"),
        ("a//b", "a%%//%%b"),
        ("___", "%%__%%_"),
        ("a``b", "a%%``%%b"),
        ("%%--%%", "%%%%--%%%%"),
    ] {
        assert_rows! { write("t2t")?: ast! { Para[str(text)] } => format!("{expected}\n"); }
    }
    assert_rows! { write("t2t")?:
        ast! { Para[Emph["--"]] } => "//%%--%%//\n";
        ast! { BulletList[[Plain["--"]]] } => "- %%--%%\n";
    }
    Ok(())
}

#[test]
fn t2t_writer_leaves_single_and_split_markup_characters_alone() -> TestResult {
    for (inlines, expected) in [
        (ast! { "-" }, "-"),
        (ast! { "a-b" }, "a-b"),
        (ast! { "-" "-" }, "--"),
        (ast! { "a/" "/b" }, "a//b"),
        (ast! { "==" }, "=="),
        (ast! { "a%%b" }, "a%%b"),
    ] {
        assert_eq!(write("t2t", vec![para(inlines)])?, format!("{expected}\n"));
    }
    Ok(())
}
