//! Checks that the Vimdoc writer always puts an empty line above a header,
//! even after a plain block or at the start of a list item, as Pandoc does.

use super::{TestResult, write};

fn padded(title: &str) -> String {
    format!("{title:<74}")
}

#[test]
fn vimdoc_writer_puts_empty_line_above_header_after_plain_like_pandoc() -> TestResult {
    let rule = "=".repeat(72);
    assert_rows! { write("vimdoc")?:
        ast! { Plain["a"] Header 1 ["b"] } => format!("a\n\n{rule}\n{}\n", padded("b"));
        ast! { Plain["a"] Header 4 ["b"] } => format!("a\n\n{}\n", padded("b"));
        ast! { BlockQuote[Plain["a"] Header 4 ["b"]] } => format!("  a\n\n  {}\n", padded("b"));
        ast! { BulletList[[Header 1 ["a"]]] } => format!("- \n\n  {rule}\n  {}\n", padded("a"));
    }
    Ok(())
}

#[test]
fn vimdoc_writer_keeps_header_spacing_elsewhere() -> TestResult {
    assert_rows! { write("vimdoc")?:
        ast! { Header 4 ["a"] } => format!("{}\n", padded("a"));
        ast! { Para["a"] Header 4 ["b"] } => format!("a\n\n{}\n", padded("b"));
        ast! { Header 4 ["a"] Header 4 ["b"] } => format!("{}\n\n{}\n", padded("a"), padded("b"));
    }
    Ok(())
}
