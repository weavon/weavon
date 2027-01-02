//! Checks the empty line that the Texinfo writer keeps after a code block,
//! a list or a rule at the end of a quotation, a float or a div.

use super::{TestResult, write_body};

#[test]
fn texinfo_writer_keeps_the_empty_line_after_a_last_code_block_like_pandoc() -> TestResult {
    let verbatim = "@verbatim\nx\n@end verbatim\n";
    assert_rows! { write_body("texinfo")?:
        ast! { BlockQuote[CodeBlock "x"] } => format!("@quotation\n\n{verbatim}\n@end quotation\n");
        ast! { BlockQuote[Para["a"] CodeBlock "x"] }
            => format!("@quotation\na\n\n{verbatim}\n@end quotation\n");
        ast! { BlockQuote[BulletList[[Plain["a"]]]] }
            => "@quotation\n@itemize\n@item\na\n@end itemize\n\n@end quotation\n";
        ast! { Figure[CodeBlock "x"] } => format!("@float\n\n{verbatim}\n@end float\n");
        ast! { BulletList[[Div[CodeBlock "x"]]] }
            => format!("@itemize\n@item\n\n{verbatim}\n@end itemize\n");
        ast! { Div[CodeBlock "x"] Para["b"] } => format!("{verbatim}\nb\n");
        ast! { BlockQuote[Para["a"]] } => "@quotation\na\n@end quotation\n";
        ast! { BulletList[[Div[Para["a"]]]] } => "@itemize\n@item\na\n@end itemize\n";
        ast! { Div[CodeBlock "x"] } => verbatim;
    }
    Ok(())
}
