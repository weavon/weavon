//! Checks that the Muse writer marks an empty paragraph, header or line with
//! an empty `<verbatim>` tag.

use weavon_ast::{Block, Inline};

use super::{TestResult, write};

fn s(text: &str) -> Vec<Inline> {
    vec![Inline::Str(text.into())]
}

#[test]
fn muse_writer_marks_an_empty_block_with_verbatim_like_pandoc() -> TestResult {
    assert_rows! { write("muse")?:
        ast! { Para[] } => "<verbatim></verbatim>\n";
        vec![Block::Plain(s(""))] => "<verbatim></verbatim>\n";
        ast! { (Block::Plain(s("a"))) Plain[] } => "a\n<verbatim></verbatim>\n";
        ast! { BulletList[[Plain[]]] } => " - <verbatim></verbatim>\n";
        ast! { BlockQuote[Para[]] } => "<quote>\n<verbatim></verbatim>\n</quote>\n";
        ast! { Header 1 [] } => "* <verbatim></verbatim>\n";
        vec![Block::LineBlock(vec![s("a"), vec![]])] => "> a\n> <verbatim></verbatim>\n";
        vec![Block::DefinitionList(vec![(s("t"), vec![ast! { Plain[] }])])]
            => " t :: <verbatim></verbatim>\n";
    }
    Ok(())
}

#[test]
fn muse_writer_keeps_a_paragraph_of_one_space_as_before() -> TestResult {
    assert_rows! { write("muse")?: ast! { Para[_] } => "<verbatim></verbatim>\n"; }
    Ok(())
}
