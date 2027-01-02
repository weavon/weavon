//! Checks that the txt2tags writer wraps doubled markup characters in a
//! header title in `%%`, piece by piece, as Pandoc does.

use weavon_ast::{Attr, Block, Inline};

use super::{TestResult, write};

fn str(text: &str) -> Inline {
    Inline::Str(text.into())
}

fn header(inlines: Vec<Inline>) -> Vec<Block> {
    vec![Block::header(1, Attr::default(), inlines)]
}

#[test]
fn t2t_writer_escapes_doubled_markup_in_header_like_pandoc() -> TestResult {
    for (title, expected) in rows! {
        ast! { "a--b" } => "= a%%--%%b =\n";
        ast! { "a---b" } => "= a%%--%%-b =\n";
        ast! { "``x``" } => "= %%``%%x%%``%% =\n";
        ast! { Strong["a__b"] } => "= a%%__%%b =\n";
        ast! { "a" _ "//" _ "b" } => "= a %%//%% b =\n";
        ast! { Code "a**b" } => "= a%%**%%b =\n";
        ast! { Math InlineMath "a--b" } => "= a%%--%%b =\n";
    } {
        assert_eq!(write("t2t", header(title))?, expected);
    }
    Ok(())
}

#[test]
fn t2t_writer_keeps_markup_split_across_header_pieces() -> TestResult {
    assert_rows! { write("t2t")?:
        header(ast! { "a-" "-b" }) => "= a--b =\n";
        header(ast! { "a-" Emph["-b"] }) => "= a--b =\n";
        header(vec![str("a-b")]) => "= a-b =\n";
    }
    Ok(())
}
