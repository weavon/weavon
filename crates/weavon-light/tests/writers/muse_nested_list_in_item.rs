//! Checks that the Muse writer starts a list that opens a list item on the
//! marker line of that item.

use super::{TestResult, write};

#[test]
fn muse_writer_starts_a_list_that_opens_an_item_on_the_marker_line_like_pandoc() -> TestResult {
    assert_rows! { write("muse")?:
        ast! { BulletList[[BulletList[[Plain["a"]]]]] } => " - - a\n";
        ast! { BulletList[[BulletList[[Plain["a"]] [Plain["b"]]]]] } => " - - a\n   - b\n";
        ast! { BulletList[[BulletList[[Plain["x"] Plain["y"]]]]] } => " - - x\n     y\n";
        ast! { BulletList[[BulletList[[BulletList[[Plain["a"]]]]]]] } => " - - - a\n";
        ast! { BulletList[[OrderedList[[Plain["a"]] [Plain["b"]]]]] } => " - 1. a\n   2. b\n";
        ast! { OrderedList[[BulletList[[Plain["a"]]]]] } => " 1. - a\n";
        ast! { BulletList[[BulletList[[Plain["a"]]] Plain["b"]]] } => " - - a\n\n   b\n";
        ast! { BulletList[[BulletList[[Plain["a"]]]] [Plain["c"]]] } => " - - a\n - c\n";
        ast! { BlockQuote[BulletList[[BulletList[[Plain["a"]]]]]] }
            => "<quote>\n - - a\n</quote>\n";
    }
    Ok(())
}

#[test]
fn muse_writer_keeps_a_list_after_a_plain_block_on_its_own_line() -> TestResult {
    assert_rows! { write("muse")?:
        ast! { BulletList[[Plain["x"] BulletList[[Plain["a"]]]]] } => " - x\n   - a\n";
    }
    Ok(())
}
