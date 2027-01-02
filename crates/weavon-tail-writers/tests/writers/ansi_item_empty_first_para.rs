//! Checks that the ANSI writer drops empty paragraphs at the start of a list
//! item, as Pandoc does.

use weavon_ast::Block;

use super::{TestResult, write_visible};

fn bullet(item: Vec<Block>) -> Vec<Block> {
    vec![Block::BulletList(vec![item])]
}

#[test]
fn ansi_writer_drops_empty_first_paragraph_in_item_like_pandoc() -> TestResult {
    for item in [
        ast! { Plain[] Plain["x"] },
        ast! { Para[] Plain["x"] },
        ast! { Plain[] Plain[] Plain["x"] },
    ] {
        assert_eq!(write_visible("ansi", bullet(item))?, "• x");
    }
    assert_rows! { write_visible("ansi")?: ast! { OrderedList[[Plain[] Plain["x"]]] } => "1. x\n"; }
    Ok(())
}

#[test]
fn ansi_writer_keeps_other_empty_first_blocks_in_item() -> TestResult {
    assert_rows! { write_visible("ansi")?:
        bullet(ast! { Plain[] }) => "• ";
        bullet(ast! { Plain[_] Plain["x"] }) => "• \n\n  x";
        bullet(ast! { Header 1 [] Plain["x"] }) => "• \n\n  x";
    }
    Ok(())
}
