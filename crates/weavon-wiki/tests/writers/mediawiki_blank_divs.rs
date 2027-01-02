//! Checks how the MediaWiki writer writes a div whose blocks write nothing.

use super::{TestResult, write};

#[test]
fn mediawiki_writer_writes_no_line_inside_a_div_of_blank_blocks_like_pandoc() -> TestResult {
    assert_rows! { write("mediawiki")?:
        ast! { Div[Plain[]] } => "<div>\n</div>\n";
        ast! { Div[Plain[] Plain[]] } => "<div>\n</div>\n";
        ast! { Div[Plain[""]] } => "<div>\n</div>\n";
        ast! { Div[RawBlock "html" ""] } => "<div>\n</div>\n";
        ast! { Div[RawBlock "latex" "x"] } => "<div>\n</div>\n";
        ast! { Div[RawBlock "mediawiki" ""] } => "<div>\n</div>\n";
        ast! { Div[RawBlock "mediawiki" "x"] } => "<div>\nx\n</div>\n";
        ast! { Div[Para[]] } => "<div>\n\n</div>\n";
        ast! { Div[BulletList[]] } => "<div>\n\n</div>\n";
        ast! { Div[] } => "<div>\n</div>\n";
        ast! { Div[Plain[_]] } => "<div>\n</div>\n";
        ast! { Div[Plain[SoftBreak]] } => "<div>\n</div>\n";
        ast! { Div[RawBlock "html" "\n"] } => "<div>\n\n</div>\n";
        ast! { Div[RawBlock "mediawiki" "\n"] } => "<div>\n\n</div>\n";
        ast! { Div[RawBlock "mediawiki" "\n\n"] } => "<div>\n\n\n</div>\n";
        ast! { Div[RawBlock "mediawiki" "" Para["x"]] } => "<div>\nx\n\n</div>\n";
        ast! { Para["a"] RawBlock "mediawiki" "" Para["b"] } => "a\n\nb\n";
        ast! { Para["a"] RawBlock "html" "" Para["b"] } => "a\n\nb\n";
    }
    Ok(())
}
