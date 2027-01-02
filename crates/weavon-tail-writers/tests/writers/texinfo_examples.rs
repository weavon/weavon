//! Checks how the Texinfo writer writes a paragraph of only code.

use weavon_ast::Block;

use super::{TestResult, write_body};

#[test]
fn texinfo_writer_writes_a_paragraph_of_only_code_as_an_example_like_pandoc() -> TestResult {
    let para = |xs| vec![Block::Para(xs)];
    assert_rows! { write_body("texinfo")?:
        para(ast! { Code "x" }) => "@example\nx\n@end example\n";
        para(ast! { Code "a`b" }) => "@example\na`b\n@end example\n";
        para(ast! { Code "a@b{c}" }) => "@example\na@@b@{c@}\n@end example\n";
        para(ast! { Code "a@b" LineBreak Code "d" }) => "@example\na@@b\nd\n@end example\n";
        para(ast! { Code "x" Code "y" }) => "@example\nx\ny\n@end example\n";
        para(ast! { LineBreak Code "x" }) => "@example\nx\n@end example\n";
        para(ast! { Code "" }) => "@example\n@end example\n";
        para(vec![]) => "@example\n@end example\n";
        ast! { Para["a"] Para[Code "x"] Para["b"] } => "a\n\n@example\nx\n@end example\n\nb\n";
        ast! { Plain[Code "x"] } => "@code{x}\n";
        para(ast! { Code "x" _ }) => "@code{x}\n";
    }
    Ok(())
}
