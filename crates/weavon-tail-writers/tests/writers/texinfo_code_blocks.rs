//! Checks the lines that the Texinfo writer writes at the end of a code block.

use super::{TestResult, write_body};

#[test]
fn texinfo_writer_writes_no_extra_line_at_the_end_of_a_code_block_like_pandoc() -> TestResult {
    assert_rows! { write_body("texinfo")?:
        ast! { CodeBlock "" } => "@verbatim\n@end verbatim\n";
        ast! { CodeBlock "\n" } => "@verbatim\n@end verbatim\n";
        ast! { CodeBlock "\n\n" } => "@verbatim\n\n@end verbatim\n";
        ast! { CodeBlock "\n\n\n" } => "@verbatim\n\n\n@end verbatim\n";
        ast! { CodeBlock "x\n\n" } => "@verbatim\nx\n@end verbatim\n";
        ast! { CodeBlock "x\n\n\n" } => "@verbatim\nx\n\n@end verbatim\n";
        ast! { Para["a"] CodeBlock "" Para["b"] } => "a\n\n@verbatim\n@end verbatim\n\nb\n";
        ast! { CodeBlock "x" } => "@verbatim\nx\n@end verbatim\n";
        ast! { CodeBlock "x\n" } => "@verbatim\nx\n@end verbatim\n";
        ast! { CodeBlock "\nx" } => "@verbatim\n\nx\n@end verbatim\n";
        ast! { CodeBlock "a\n\nb" } => "@verbatim\na\n\nb\n@end verbatim\n";
        ast! { CodeBlock " \n" } => "@verbatim\n \n@end verbatim\n";
    }
    Ok(())
}
