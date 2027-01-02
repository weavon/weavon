//! Checks how the Jira writer writes a link with no text.

use weavon_ast::{Attr, Block, Inline, Target};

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
    assert_rows! { write("jira")?:
        para(ast! { Link[] -> "u" }) => "[u]\n";
        para(ast! { Link[] -> "https://x.org" }) => "[https://x.org]\n";
        para(ast! { Link[] -> "mailto:a@b.c" }) => "[mailto:a@b.c]\n";
        para(ast! { Link[] -> "#x" }) => "[#x]\n";
        para(ast! { Link[] -> ("u", "t") }) => "[u]\n";
        para(ast! { Link[""] -> "u" }) => "[u]\n";
        para(ast! { Link {"i"} [] -> "u" }) => "[u]\n";
        para(ast! { Link[] -> "" }) => "[]\n";
        para(ast! { "a" Link[] -> "u" "b" }) => "a[u]b\n";
        ast! { Header 1 [Link[] -> "u"] } => "h1. {anchor:}[u]\n";
        para(ast! { Link["x"] -> "u" }) => "[x|u]\n";
        para(ast! { Link[_] -> "u" }) => "[ |u]\n";
    }
    Ok(())
}

#[test]
fn jira_writer_keeps_the_bar_of_a_link_that_holds_raw_jira_like_pandoc() -> TestResult {
    for (inlines, expected) in [
        (ast! { RawInline "jira" "" }, "[|u]\n"),
        (ast! { Span[RawInline "jira" ""] }, "[|u]\n"),
        (ast! { "" RawInline "jira" "" }, "[|u]\n"),
        (ast! { RawInline "html" "" }, "[u]\n"),
        (ast! { RawInline "JIRA" "" }, "[u]\n"),
        (ast! { Span[] }, "[u]\n"),
    ] {
        let blocks = vec![Block::Para(vec![link("", inlines, "u", "")])];
        assert_eq!(write("jira", blocks)?, expected);
    }
    Ok(())
}
