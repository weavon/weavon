//! Checks when the Muse writer writes code as a `<code>` tag next to other
//! text.

use super::{TestResult, write};

#[test]
fn muse_writer_writes_a_code_tag_next_to_a_word_like_pandoc() -> TestResult {
    assert_rows! { write("muse")?:
        ast! { Para[Code "x" "a"] } => "<code>x</code>a\n";
        ast! { Para["a" Code "x"] } => "a<code>x</code>\n";
        ast! { Para["a" Code "x" "b"] } => "a<code>x</code>b\n";
        ast! { Para[Code "x" "1"] } => "<code>x</code>1\n";
        ast! { Para["é" Code "x"] } => "é<code>x</code>\n";
        ast! { Para["a" "" Code "x"] } => "a<code>x</code>\n";
        ast! { Para["a" Code "x" Code "y"] } => "a<code>xy</code>\n";
        ast! { Para[Code "x" "*a"] } => "<code>x</code><verbatim>*a</verbatim>\n";
        ast! { Para[Emph["b"] Code "x"] } => "*b*<code>x</code>\n";
        ast! { Para[Strong["b"] Code "x"] } => "**b**<code>x</code>\n";
        ast! { Para[Underline["b"] Code "x"] } => "_b_<code>x</code>\n";
        ast! { Para[Code "x" Emph["b"] Code "y"] } => "=x=*b*<code>y</code>\n";
        ast! { Para[Emph["a" Code "x"]] } => "*a<code>x</code>*\n";
        ast! { Para["." Code "x"] } => ".=x=\n";
        ast! { Para[Code "x" "."] } => "=x=.\n";
        ast! { Para["a" _ Code "x"] } => "a =x=\n";
        ast! { Para["a*" Code "x"] } => "<verbatim>a*</verbatim>=x=\n";
        ast! { Para[Code "x" Emph["b"]] } => "=x=*b*\n";
    }
    Ok(())
}
