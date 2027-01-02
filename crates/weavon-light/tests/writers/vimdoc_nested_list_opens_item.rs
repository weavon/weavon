//! Checks that the Vimdoc writer starts a list that opens a list item on the
//! item's marker line, as Pandoc does.

use weavon_ast::{Block, Inline};

use super::{TestResult, write};

fn plain(text: &str) -> Vec<Block> {
    ast! { Plain[(Inline::Str(text.into()))] }
}

#[test]
fn vimdoc_writer_starts_nested_list_on_marker_line_like_pandoc() -> TestResult {
    let inner = Block::BulletList(vec![plain("a"), plain("b")]);
    assert_rows! { write("vimdoc")?:
        ast! { BulletList[[(inner.clone())]] } => "- - a\n  - b\n";
        ast! { BulletList[[BulletList[[(Block::BulletList(vec![plain("a")]))]]]] } => "- - - a\n";
        ast! { OrderedList[[inner]] } => "1. - a\n   - b\n";
    }
    Ok(())
}

#[test]
fn vimdoc_writer_keeps_blocks_after_nested_list() -> TestResult {
    let mut item = vec![Block::BulletList(vec![plain("a")])];
    item.extend(plain("b"));
    assert_eq!(
        write("vimdoc", vec![Block::BulletList(vec![item, plain("c")])])?,
        "- - a\n\n  b\n- c\n"
    );
    Ok(())
}
