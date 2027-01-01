//! Checks that the Muse writer marks an empty paragraph, header or line with
//! an empty `<verbatim>` tag.

use weavon_ast::{Attr, Block, Inline};

use super::{TestResult, write};

fn s(text: &str) -> Vec<Inline> {
    vec![Inline::Str(text.into())]
}

#[test]
fn muse_writer_marks_an_empty_block_with_verbatim_like_pandoc() -> TestResult {
    let cases = [
        (vec![Block::Para(vec![])], "<verbatim></verbatim>\n"),
        (vec![Block::Plain(s(""))], "<verbatim></verbatim>\n"),
        (
            vec![Block::Plain(s("a")), Block::Plain(vec![])],
            "a\n<verbatim></verbatim>\n",
        ),
        (
            vec![Block::BulletList(vec![vec![Block::Plain(vec![])]])],
            " - <verbatim></verbatim>\n",
        ),
        (
            vec![Block::BlockQuote(vec![Block::Para(vec![])])],
            "<quote>\n<verbatim></verbatim>\n</quote>\n",
        ),
        (
            vec![Block::header(1, Attr::default(), vec![])],
            "* <verbatim></verbatim>\n",
        ),
        (
            vec![Block::LineBlock(vec![s("a"), vec![]])],
            "> a\n> <verbatim></verbatim>\n",
        ),
        (
            vec![Block::DefinitionList(vec![(
                s("t"),
                vec![vec![Block::Plain(vec![])]],
            )])],
            " t :: <verbatim></verbatim>\n",
        ),
    ];
    for (blocks, expected) in cases {
        assert_eq!(write("muse", blocks)?, expected);
    }
    Ok(())
}

#[test]
fn muse_writer_keeps_a_paragraph_of_one_space_as_before() -> TestResult {
    assert_eq!(
        write("muse", vec![Block::Para(vec![Inline::Space])])?,
        "<verbatim></verbatim>\n"
    );
    Ok(())
}
