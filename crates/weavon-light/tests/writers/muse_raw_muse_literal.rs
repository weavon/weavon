//! Checks how the Muse writer writes raw blocks, including raw Muse.

use super::{TestResult, write};

#[test]
fn muse_writer_wraps_every_raw_block_in_a_literal_tag_like_pandoc() -> TestResult {
    assert_rows! { write("muse")?:
        ast! { RawBlock "muse" "x" } => "<literal style=\"muse\">\nx\n</literal>\n";
        ast! { RawBlock "muse" "x" Para["b"] } => "<literal style=\"muse\">\nx\n</literal>\n\nb\n";
        ast! { RawBlock "muse" "x\ny" } => "<literal style=\"muse\">\nx\ny\n</literal>\n";
        ast! { RawBlock "muse" "x\n\n" } => "<literal style=\"muse\">\nx\n\n</literal>\n";
        ast! { RawBlock "muse" "" } => "<literal style=\"muse\">\n</literal>\n";
        ast! { RawBlock "html" "" } => "<literal style=\"html\">\n</literal>\n";
        ast! { RawBlock "html" "x\n\n" } => "<literal style=\"html\">\nx\n\n</literal>\n";
        ast! { BlockQuote[RawBlock "muse" "x"] }
            => "<quote>\n\n<literal style=\"muse\">\nx\n</literal>\n</quote>\n";
        ast! { BulletList[[RawBlock "muse" "x"]] }
            => " - \n\n   <literal style=\"muse\">\n   x\n   </literal>\n";
        ast! { RawBlock "html" "x" } => "<literal style=\"html\">\nx\n</literal>\n";
    }
    Ok(())
}
