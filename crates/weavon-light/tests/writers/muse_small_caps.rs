//! Checks how the Muse writer writes small caps, which Muse has no markup
//! for and so writes as emphasis.

use super::{TestResult, write};

#[test]
fn muse_writer_writes_small_caps_as_emphasis_like_pandoc() -> TestResult {
    assert_rows! { write("muse")?:
        ast! { Para[SmallCaps["a"]] } => "*a*\n";
        ast! { Para[SmallCaps["a" _ "b"]] } => "*a b*\n";
        ast! { Para[SmallCaps[]] } => "<em></em>\n";
        ast! { Para["x" SmallCaps["a"] "y"] } => "x<em>a</em>y\n";
        ast! { Para[SmallCaps[" a"]] } => "<em> a</em>\n";
        ast! { Para[Emph[SmallCaps["a"]]] } => "**a**\n";
        ast! { Para[SmallCaps[Emph["a"]]] } => "**a**\n";
        ast! { Para[SmallCaps[SmallCaps["a"]]] } => "**a**\n";
        ast! { Para[Strong[SmallCaps["a"]]] } => "***a***\n";
        ast! { Para[Emph["a"] SmallCaps["b"]] } => "*ab*\n";
        ast! { Para[SmallCaps["a"] Emph["b"]] } => "*ab*\n";
        ast! { Para[SmallCaps["a"] SmallCaps["b"]] } => "*ab*\n";
        ast! { Para[SmallCaps["a*b"]] } => "*<verbatim>a*b</verbatim>*\n";
        ast! { Header 1 [SmallCaps["a"]] } => "* *a*\n";
    }
    Ok(())
}
