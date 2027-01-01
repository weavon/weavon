//! Checks how the Jira writer writes a link with no text.

use weavon_ast::{Attr, Block, Format, Inline, Target};

use super::{TestResult, write};

fn link(id: &str, inlines: Vec<Inline>, url: &str, title: &str) -> Inline {
    Inline::link(
        Attr::new(id, vec![], vec![]),
        inlines,
        Target::new(url, title),
    )
}

#[test]
fn jira_writer_writes_a_link_with_no_text_as_its_target_like_pandoc() -> TestResult {
    let para = |xs| vec![Block::Para(xs)];
    let s = |text: &str| Inline::Str(text.into());
    let cases = [
        (para(vec![link("", vec![], "u", "")]), "[u]\n"),
        (
            para(vec![link("", vec![], "https://x.org", "")]),
            "[https://x.org]\n",
        ),
        (
            para(vec![link("", vec![], "mailto:a@b.c", "")]),
            "[mailto:a@b.c]\n",
        ),
        (para(vec![link("", vec![], "#x", "")]), "[#x]\n"),
        (para(vec![link("", vec![], "u", "t")]), "[u]\n"),
        (para(vec![link("", vec![s("")], "u", "")]), "[u]\n"),
        (para(vec![link("i", vec![], "u", "")]), "[u]\n"),
        (para(vec![link("", vec![], "", "")]), "[]\n"),
        (
            para(vec![s("a"), link("", vec![], "u", ""), s("b")]),
            "a[u]b\n",
        ),
        (
            vec![Block::header(
                1,
                Attr::default(),
                vec![link("", vec![], "u", "")],
            )],
            "h1. {anchor:}[u]\n",
        ),
        (para(vec![link("", vec![s("x")], "u", "")]), "[x|u]\n"),
        (
            para(vec![link("", vec![Inline::Space], "u", "")]),
            "[ |u]\n",
        ),
    ];
    for (blocks, expected) in cases {
        assert_eq!(write("jira", blocks)?, expected);
    }
    Ok(())
}

#[test]
fn jira_writer_keeps_the_bar_of_a_link_that_holds_raw_jira_like_pandoc() -> TestResult {
    let raw = |format: &str| Inline::RawInline(Box::new((Format(format.into()), "".into())));
    let span = |inlines| Inline::span(Attr::default(), inlines);
    let cases = [
        (vec![raw("jira")], "[|u]\n"),
        (vec![span(vec![raw("jira")])], "[|u]\n"),
        (vec![Inline::Str("".into()), raw("jira")], "[|u]\n"),
        (vec![raw("html")], "[u]\n"),
        (vec![raw("JIRA")], "[u]\n"),
        (vec![span(vec![])], "[u]\n"),
    ];
    for (inlines, expected) in cases {
        let blocks = vec![Block::Para(vec![link("", inlines, "u", "")])];
        assert_eq!(write("jira", blocks)?, expected);
    }
    Ok(())
}
