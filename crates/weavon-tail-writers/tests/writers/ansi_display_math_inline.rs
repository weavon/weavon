//! Checks that the ANSI writer keeps display math on the line of the text
//! around it, as Pandoc does.

use super::{TestResult, write_visible};

#[test]
fn ansi_writer_keeps_display_math_in_line_like_pandoc() -> TestResult {
    assert_rows! { write_visible("ansi")?:
        ast! { Para[Math DisplayMath "a" "b"] } => "ab";
        ast! { Para["a" _ Math DisplayMath "b" _ "c"] } => "a b c";
        ast! { BulletList[[Plain[Math DisplayMath "a" "b"]]] } => "• ab";
    }
    Ok(())
}

#[test]
fn ansi_writer_keeps_line_break_after_display_math() -> TestResult {
    assert_rows! { write_visible("ansi")?:
        ast! { Para[Math DisplayMath "a"] } => "a";
        ast! { Para[Math DisplayMath "a" LineBreak "b"] } => "a\nb";
    }
    Ok(())
}
