//! Checks how the Muse writer writes underlined text.

use super::{TestResult, write};

#[test]
fn muse_writer_writes_underline_with_underscores_like_pandoc() -> TestResult {
    assert_rows! { write("muse")?:
        ast! { Para[Underline["a"]] } => "_a_\n";
        ast! { Para[Underline["a" _ "b"]] } => "_a b_\n";
        ast! { Para[Underline[]] } => "__\n";
        ast! { Para["x" Underline["a"] "y"] } => "x_a_y\n";
        ast! { Para[Underline[Emph["a"]]] } => "_*a*_\n";
        ast! { Para[Strong[Underline["a"]]] } => "**_a_**\n";
        ast! { Para[Underline[Underline["a"]]] } => "__a__\n";
        ast! { Para[Underline["a=b"]] } => "_<verbatim>a=b</verbatim>_\n";
        ast! { Header 1 [Underline["a"]] } => "* _a_\n";
    }
    Ok(())
}
