//! Checks the empty line that the Texinfo writer writes before a code block.

use super::{TestResult, write_body};

#[test]
fn texinfo_writer_writes_an_empty_line_before_a_code_block_like_pandoc() -> TestResult {
    assert_rows! { write_body("texinfo")?:
        ast! { BulletList[[CodeBlock "x"]] }
            => "@itemize\n@item\n\n@verbatim\nx\n@end verbatim\n\n@end itemize\n";
        ast! { BulletList[[Plain["a"] CodeBlock "x"]] }
            => "@itemize\n@item\na\n\n@verbatim\nx\n@end verbatim\n\n@end itemize\n";
        ast! { BulletList[[CodeBlock "x" Para["a"]]] }
            => "@itemize\n@item\n\n@verbatim\nx\n@end verbatim\n\na\n\n@end itemize\n";
        ast! { BulletList[[CodeBlock "x"] [Plain["b"]]] }
            => "@itemize\n@item\n\n@verbatim\nx\n@end verbatim\n\n@item\nb\n@end itemize\n";
        ast! { BlockQuote[CodeBlock "x" Para["a"]] }
            => "@quotation\n\n@verbatim\nx\n@end verbatim\n\na\n@end quotation\n";
        ast! { CodeBlock "x" } => "@verbatim\nx\n@end verbatim\n";
        ast! { Para["a"] CodeBlock "x" } => "a\n\n@verbatim\nx\n@end verbatim\n";
        ast! { Plain["a"] CodeBlock "x" } => "a\n\n@verbatim\nx\n@end verbatim\n";
        ast! { LineBlock[["a"]] CodeBlock "x" } => "a\n\n@verbatim\nx\n@end verbatim\n";
    }
    Ok(())
}
