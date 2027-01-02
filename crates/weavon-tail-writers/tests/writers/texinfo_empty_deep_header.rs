//! Checks how the Texinfo writer writes a header below level 4 that is empty
//! or holds only code.

use weavon_ast::{Attr, Inline};

use super::{TestResult, write_body};

#[test]
fn texinfo_writer_writes_an_empty_deep_header_as_an_example_like_pandoc() -> TestResult {
    let empty = "@example\n@end example\n";
    let code = Inline::Code(Box::new((Attr::default(), "x".into())));
    assert_rows! { write_body("texinfo")?:
        ast! { Header 7 [] } => empty;
        ast! { Header 5 [] } => empty;
        ast! { Header 7 [] Para["b"] } => format!("{empty}b\n");
        ast! { Header 7 [code] } => "@example\nx\n@end example\n";
        ast! { Header 7 [LineBreak] } => empty;
        ast! { BlockQuote[Header 7 []] } => format!("@quotation\n{empty}@end quotation\n");
        ast! { BulletList[[Header 7 []]] } => format!("@itemize\n@item\n{empty}@end itemize\n");
        ast! { Header 7 ["a"] } => "a\n";
    }
    Ok(())
}
