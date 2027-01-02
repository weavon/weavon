//! Checks how the Muse writer writes empty inline code.

use super::{TestResult, write};

#[test]
fn muse_writer_writes_empty_code_as_a_code_tag_like_pandoc() -> TestResult {
    assert_rows! { write("muse")?:
        ast! { Para[Code ""] } => "<code></code>\n";
        ast! { Para["a" Code "" "b"] } => "a<code></code>b\n";
        ast! { Header 1 [Code ""] } => "* <code></code>\n";
        ast! { Para[Code "x"] } => "=x=\n";
        ast! { Para[Code "a=b"] } => "<code>a=b</code>\n";
        ast! { Para[Code " x"] } => "<code> x</code>\n";
    }
    Ok(())
}
