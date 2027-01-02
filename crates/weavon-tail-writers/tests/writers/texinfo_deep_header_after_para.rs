//! Checks the line break that the Texinfo writer writes before a header
//! below level 4.

use weavon_ast::{Attr, Block, Inline};

use super::{TestResult, write_body};

fn header(level: i64, text: &str) -> Block {
    let items = if text.is_empty() {
        Vec::new()
    } else {
        vec![Inline::Str(text.into())]
    };
    Block::header(level, Attr::default(), items)
}

#[test]
fn texinfo_writer_starts_a_deep_header_on_the_next_line_like_pandoc() -> TestResult {
    assert_rows! { write_body("texinfo")?:
        ast! { Para["a"] header(5, "b") } => "a\nb\n";
        ast! { Para["a"] header(7, "b") Para["c"] } => "a\nb\nc\n";
        ast! { Para["a"] header(5, "b") header(5, "c") } => "a\nb\nc\n";
        ast! { header(5, "b") Para["c"] header(6, "d") Para["e"] header(5, "f") }
            => "b\nc\nd\ne\nf\n";
        ast! { Para["a"] header(7, "") } => "a\n@example\n@end example\n";
        ast! { BlockQuote[Para["a"]] header(5, "b") } => "@quotation\na\n@end quotation\nb\n";
        ast! { Div[Para["a"]] header(5, "b") } => "a\nb\n";
        ast! { Para["a"] header(5, "b") CodeBlock "x" } => "a\nb\n\n@verbatim\nx\n@end verbatim\n";
        ast! { Para["a"] Div[header(5, "b")] } => "a\n\nb\n";
        ast! { Para["a"] Para["b"] } => "a\n\nb\n";
        ast! { Para["a"] header(2, "b") } => "a\n\n@node b\n@section b\n";
    }
    Ok(())
}
