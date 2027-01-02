//! Checks how the MediaWiki writer writes a heading with no text or with edge spaces.

use weavon_ast::{Block, Inline};

use super::{TestResult, write};

#[test]
fn mediawiki_writer_writes_one_space_in_an_empty_heading_like_pandoc() -> TestResult {
    assert_rows! { write("mediawiki")?:
        ast! { Header 1 [] } => "= =\n";
        ast! { Header 2 [] } => "== ==\n";
        ast! { Header 1 [""] } => "= =\n";
        ast! { Header 1 [_] } => "= =\n";
        ast! { Header 1 {"x"} [] } => "<span id=\"x\"></span>\n= =\n";
        ast! { Para["a"] Header 1 [] Para["b"] } => "a\n\n= =\n\nb\n";
        ast! { Header 1 ["a"] } => "= a =\n";
        ast! { Header 1 [LineBreak] } => "= <br />\n=\n";
    }
    Ok(())
}

#[test]
fn mediawiki_writer_trims_a_heading_in_a_quote_like_pandoc() -> TestResult {
    let a = || Inline::Str("a".into());
    let quote = |blocks| vec![Block::BlockQuote(blocks)];
    assert_rows! { write("mediawiki")?:
        quote(ast! { Header 2 [_ a()] }) => "<blockquote>== a ==\n</blockquote>\n";
        quote(ast! { Header 1 [SoftBreak a() _] }) => "<blockquote>= a =\n</blockquote>\n";
        quote(ast! { Div[Header 2 [_ a()]] })
            => "<blockquote><div>\n== a ==\n\n</div>\n</blockquote>\n";
        quote(ast! { BulletList[[Header 1 [_ a()]]] })
            => "<blockquote><ul>\n<li>= a =</li></ul>\n</blockquote>\n";
        quote(ast! { Plain[_ a()] }) => "<blockquote> a\n</blockquote>\n";
    }
    Ok(())
}
