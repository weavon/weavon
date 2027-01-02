//! Checks how the Muse writer writes a header inside a list item or a
//! definition.

use weavon_ast::{Attr, Block, Inline};

use super::{TestResult, write};

fn header(level: i64, id: &str, text: &str) -> Block {
    let attr = Attr {
        id: id.into(),
        ..Attr::default()
    };
    Block::header(level, attr, vec![Inline::Str(text.into())])
}

#[test]
fn muse_writer_writes_a_header_in_a_list_item_as_text_like_pandoc() -> TestResult {
    assert_rows! { write("muse")?:
        ast! { BulletList[[header(1, "", "a")]] } => " - \n\n   a\n";
        ast! { BulletList[[Plain["a"] header(2, "", "b")]] } => " - a\n\n   b\n";
        ast! { BulletList[[header(7, "", "a")]] } => " - \n\n   a\n";
        ast! { OrderedList[[header(1, "", "a")]] } => " 1. \n\n    a\n";
        ast! { DefinitionList[["t"] ([header(1, "", "a")])] } => " t :: \n\n      a\n";
        ast! { BulletList[[header(1, "i", "a")]] } => " - \n\n   #i\n   a\n";
        ast! { BulletList[[header(1, "", "a")]] header(1, "", "b") } => " - \n\n   a\n\n* b\n";
        ast! { BlockQuote[header(1, "", "a")] } => "<quote>\n\n* a\n</quote>\n";
    }
    Ok(())
}
