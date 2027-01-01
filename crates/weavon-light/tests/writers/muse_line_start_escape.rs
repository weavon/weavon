//! Checks when the Muse writer escapes the start of a line that would read
//! as a rule or a list marker.

use weavon_ast::{Block, Inline, ListAttributes};

use super::{TestResult, write};

fn s(text: &str) -> Inline {
    Inline::Str(text.into())
}

fn item(xs: Vec<Inline>) -> Block {
    Block::BulletList(vec![vec![Block::Plain(xs)]])
}

#[test]
fn muse_writer_escapes_a_rule_at_the_start_of_a_line_like_pandoc() -> TestResult {
    let cases = [
        (
            vec![Block::Para(vec![s("----")])],
            "<verbatim></verbatim>----\n",
        ),
        (
            vec![Block::Para(vec![s("-----")])],
            "<verbatim></verbatim>-----\n",
        ),
        (
            vec![Block::Para(vec![s("----"), Inline::Space, s("a")])],
            "<verbatim></verbatim>---- a\n",
        ),
        (
            vec![Block::Para(vec![s("a"), Inline::LineBreak, s("----")])],
            "a<br>\n<verbatim></verbatim>----\n",
        ),
        (vec![Block::Para(vec![s("----a")])], "----a\n"),
        (vec![Block::Para(vec![s("---")])], "---\n"),
    ];
    for (blocks, expected) in cases {
        assert_eq!(write("muse", blocks)?, expected);
    }
    Ok(())
}

#[test]
fn muse_writer_escapes_a_list_marker_in_a_nested_block_like_pandoc() -> TestResult {
    let note = |xs| Block::Para(vec![s("x"), Inline::Note(vec![Block::Para(xs)])]);
    let cases = [
        (
            vec![item(vec![s("-"), Inline::Space, s("a")])],
            " - <verbatim></verbatim>- a\n",
        ),
        (vec![item(vec![s("1.")])], " - <verbatim></verbatim>1.\n"),
        (
            vec![item(vec![s("12."), Inline::Space, s("a")])],
            " - <verbatim></verbatim>12. a\n",
        ),
        (vec![item(vec![s("iv.")])], " - <verbatim></verbatim>iv.\n"),
        (vec![item(vec![s("M.")])], " - <verbatim></verbatim>M.\n"),
        (
            vec![item(vec![s(""), s("1.")])],
            " - <verbatim></verbatim>1.\n",
        ),
        (
            vec![item(vec![
                s("a"),
                Inline::LineBreak,
                s("-"),
                Inline::Space,
                s("b"),
            ])],
            " - a<br>\n   <verbatim></verbatim>- b\n",
        ),
        (
            vec![Block::ordered_list(
                ListAttributes::default(),
                vec![vec![Block::Plain(vec![s("-"), Inline::Space, s("a")])]],
            )],
            " 1. <verbatim></verbatim>- a\n",
        ),
        (
            vec![Block::DefinitionList(vec![(
                vec![s("t")],
                vec![vec![Block::Plain(vec![s("1.")])]],
            )])],
            " t :: <verbatim></verbatim>1.\n",
        ),
        (
            vec![note(vec![s("1.")])],
            "x[1]\n\n[1] <verbatim></verbatim>1.\n",
        ),
    ];
    for (blocks, expected) in cases {
        assert_eq!(write("muse", blocks)?, expected);
    }
    Ok(())
}

#[test]
fn muse_writer_keeps_other_line_starts_plain() -> TestResult {
    let cases = [
        (vec![Block::Para(vec![s("1.")])], "1.\n"),
        (
            vec![Block::Para(vec![s("-"), Inline::Space, s("a")])],
            "- a\n",
        ),
        (vec![item(vec![s("1.a")])], " - 1.a\n"),
        (vec![item(vec![s("Ab.")])], " - Ab.\n"),
        (vec![item(vec![s("1)")])], " - 1)\n"),
        (vec![item(vec![s("-a")])], " - -a\n"),
        (vec![item(vec![Inline::Emph(vec![s("1.")])])], " - *1.*\n"),
        (
            vec![item(vec![s("a"), Inline::SoftBreak, s("1.")])],
            " - a 1.\n",
        ),
        (
            vec![Block::BulletList(vec![vec![Block::LineBlock(vec![vec![
                s("1."),
            ]])]])],
            " - > 1.\n",
        ),
    ];
    for (blocks, expected) in cases {
        assert_eq!(write("muse", blocks)?, expected);
    }
    Ok(())
}
