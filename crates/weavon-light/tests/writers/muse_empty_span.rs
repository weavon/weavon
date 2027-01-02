//! Checks how the Muse writer writes a span without attributes.

use weavon_ast::{Attr, Block, Inline};

use super::{TestResult, write};

#[test]
fn muse_writer_writes_a_class_tag_for_a_span_without_attributes_like_pandoc() -> TestResult {
    let para = |xs: Vec<Inline>| vec![Block::Para(xs)];
    assert_rows! { write("muse")?:
        para(ast! { Span["a"] }) => "<class>a</class>\n";
        para(ast! { Span["a"] Emph["b"] }) => "<class>a</class>*b*\n";
        para(ast! { "x" _ Span["a"] _ "y" }) => "x <class>a</class> y\n";
        para(ast! { Span[] }) => "<class></class>\n";
        para(ast! { Span[Emph["a"]] }) => "<class>*a*</class>\n";
        ast! { Plain[Span["a"]] } => "<class>a</class>\n";
        ast! { Header 1 [Span["a"]] } => "* <class>a</class>\n";
        para(vec![Inline::Span(Box::new((Attr { classes: vec!["c".into()], ..Attr::default() },
            ast! { "a" })))])
            => "<class name=\"c\">a</class>\n";
    }
    Ok(())
}
