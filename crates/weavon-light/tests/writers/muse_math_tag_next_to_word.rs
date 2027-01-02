//! Checks when the Muse writer writes inline math, which becomes emphasis, as
//! an `<em>` tag next to other text.

use super::{TestResult, write};

#[test]
fn muse_writer_writes_math_next_to_a_word_as_a_tag_like_pandoc() -> TestResult {
    assert_rows! { write("muse")?:
        ast! { Para[Math InlineMath "a" "b"] } => "<em>a</em>b\n";
        ast! { Para["b" Math InlineMath "a"] } => "b<em>a</em>\n";
        ast! { Para["b" Math InlineMath "a" "c"] } => "b<em>a</em>c\n";
        ast! { Para[Math InlineMath "\\alpha" "b"] } => "<em>α</em>b\n";
        ast! { Para[Math DisplayMath "a" "b"] } => "<em>a</em>b\n";
        ast! { Para[Math InlineMath "a" "*b"] } => "<em>a</em><verbatim>*b</verbatim>\n";
        ast! { Para[Math InlineMath "a" Code "x"] } => "*a*<code>x</code>\n";
        ast! { Para[Math InlineMath "a" Strong["b"]] } => "*a*<strong>b</strong>\n";
        ast! { Para[Math InlineMath "a" "."] } => "*a*.\n";
        ast! { Para[Math InlineMath "a" _ "b"] } => "*a* b\n";
        ast! { Para[Math InlineMath "2" "b"] } => "2b\n";
        ast! { Para[Math InlineMath "x^2" "b"] } => "*x*<sup>2</sup>b\n";
    }
    Ok(())
}
