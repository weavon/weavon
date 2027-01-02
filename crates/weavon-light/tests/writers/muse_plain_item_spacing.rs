//! Checks that the Muse writer writes a block right below a plain block in a
//! list item, without an empty line, as between top level blocks.

use weavon_ast::{Attr, Block};

use super::{TestResult, write};

#[test]
fn muse_writer_writes_a_block_after_a_plain_item_block_without_a_gap_like_pandoc() -> TestResult {
    let code = Block::CodeBlock(Box::new((Attr::default(), "c".into())));
    assert_rows! { write("muse")?:
        ast! { BulletList[[Plain["x"] Plain["y"]]] } => " - x\n   y\n";
        ast! { BulletList[[Plain["x"] Para["y"]]] } => " - x\n   y\n";
        ast! { BulletList[[Plain["x"] Plain["y"] Plain["z"]]] } => " - x\n   y\n   z\n";
        ast! { BulletList[[Plain["x"] code]] } => " - x\n   <example>\n   c\n   </example>\n";
        ast! { BulletList[[Plain["x"] LineBlock[["y"]]]] } => " - x\n   > y\n";
        ast! { OrderedList[[Plain["x"] Plain["y"]]] } => " 1. x\n    y\n";
        ast! { BulletList[[Div[Plain["x"]] Para["y"]]] } => " - x\n   y\n";
    }
    Ok(())
}

#[test]
fn muse_writer_keeps_the_gap_after_a_paragraph_or_before_a_rule() -> TestResult {
    assert_rows! { write("muse")?:
        ast! { BulletList[[Para["x"] Plain["y"]]] } => " - x\n\n   y\n";
        ast! { BulletList[[Plain["x"] HorizontalRule]] } => " - x\n\n   ----\n";
        ast! { BulletList[[Plain["x"] BlockQuote[Para["q"]]]] }
            => " - x\n\n   <quote>\n   q\n   </quote>\n";
    }
    Ok(())
}
