//! Checks how the Texinfo writer writes a line block of only code.

use super::{TestResult, write_body};

#[test]
fn texinfo_writer_writes_a_line_block_of_only_code_as_an_example_like_pandoc() -> TestResult {
    assert_rows! { write_body("texinfo")?:
        ast! { LineBlock[[]] } => "@example\n@end example\n";
        ast! { LineBlock[[] []] } => "@example\n@end example\n";
        ast! { LineBlock[[Code "x"]] } => "@example\nx\n@end example\n";
        ast! { LineBlock[[Code "x"] [Code "y"]] } => "@example\nx\ny\n@end example\n";
        ast! { LineBlock[[Code "x" Code "y"]] } => "@example\nx\ny\n@end example\n";
        ast! { LineBlock[[Code "a@b"]] } => "@example\na@@b\n@end example\n";
        ast! { LineBlock[[Code ""]] } => "@example\n@end example\n";
        ast! { LineBlock[[] [Code "x"]] } => "@example\nx\n@end example\n";
        ast! { Para["a"] LineBlock[[]] Para["b"] } => "a\n\n@example\n@end example\nb\n";
        ast! { BlockQuote[LineBlock[[Code "x"]]] }
            => "@quotation\n@example\nx\n@end example\n@end quotation\n";
        ast! { LineBlock[["a"] ["b"]] } => "a@*\nb\n";
        ast! { LineBlock[[Code "x" "a"]] } => "@code{x}a\n";
        ast! { LineBlock[["a"] []] } => "a@*\n";
    }
    Ok(())
}
