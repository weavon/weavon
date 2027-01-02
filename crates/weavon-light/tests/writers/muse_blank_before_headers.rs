//! Checks the empty line that the Muse writer writes before a header.

use weavon_ast::Block;

use super::{TestResult, write};

#[test]
fn muse_writer_writes_an_empty_line_before_a_header_like_pandoc() -> TestResult {
    let quote = Block::BlockQuote;
    assert_rows! { write("muse")?:
        vec![quote(ast! { Header 1 ["a"] })] => "<quote>\n\n* a\n</quote>\n";
        vec![quote(ast! { Header 2 ["a"] Para["b"] })] => "<quote>\n\n** a\n\nb\n</quote>\n";
        ast! { Plain["a"] Header 1 ["b"] } => "a\n\n* b\n";
        ast! { Plain["a"] Header 3 ["b"] } => "a\n\n*** b\n";
        vec![quote(ast! { Plain["a"] Header 1 ["b"] })] => "<quote>\na\n\n* b\n</quote>\n";
        vec![quote(ast! { Div[Header 1 ["a"]] })] => "<quote>\n\n* a\n</quote>\n";
        ast! { Header 1 ["a"] } => "* a\n";
        ast! { Para["a"] Header 1 ["b"] } => "a\n\n* b\n";
        ast! { Header 1 ["a"] Header 1 ["b"] } => "* a\n\n* b\n";
    }
    Ok(())
}
