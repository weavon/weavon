//! Checks the empty line that the Muse writer writes before a quote, a
//! rule or a raw block of another format.

use super::{TestResult, write};

#[test]
fn muse_writer_writes_an_empty_line_before_quotes_rules_and_raw_blocks_like_pandoc() -> TestResult {
    assert_rows! { write("muse")?:
        ast! { BulletList[[BlockQuote[Para["a"]]]] } => " - \n\n   <quote>\n   a\n   </quote>\n";
        ast! { BulletList[[HorizontalRule Para["b"]]] } => " - \n\n   ----\n\n   b\n";
        ast! { BulletList[[RawBlock "html" "x"]] }
            => " - \n\n   <literal style=\"html\">\n   x\n   </literal>\n";
        ast! { DefinitionList[["t"] ([HorizontalRule])] } => " t :: \n\n      ----\n";
        ast! { BlockQuote[BlockQuote[Para["a"]]] } => "<quote>\n\n<quote>\na\n</quote>\n</quote>\n";
        ast! { BlockQuote[RawBlock "html" "x"] }
            => "<quote>\n\n<literal style=\"html\">\nx\n</literal>\n</quote>\n";
        ast! { BlockQuote[HorizontalRule] } => "<quote>\n\n----\n</quote>\n";
        ast! { Plain["a"] BlockQuote[Para["b"]] } => "a\n\n<quote>\nb\n</quote>\n";
        ast! { BlockQuote[Para["a"]] } => "<quote>\na\n</quote>\n";
        ast! { Para["a"] BlockQuote[Para["b"]] } => "a\n\n<quote>\nb\n</quote>\n";
        ast! { BulletList[[Plain["a"] BlockQuote[Para["b"]]]] }
            => " - a\n\n   <quote>\n   b\n   </quote>\n";
    }
    Ok(())
}
