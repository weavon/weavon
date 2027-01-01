//! Checks when the Haddock writer writes a link without its label.

use weavon_ast::{Attr, Block, Inline, Target};

use super::{TestResult, write};

fn link(label: &str, url: &str) -> Block {
    link_with(vec![Inline::Str(label.into())], url)
}

fn link_with(label: Vec<Inline>, url: &str) -> Block {
    Block::Para(vec![Inline::link(
        Attr::default(),
        label,
        Target::new(url, ""),
    )])
}

#[test]
fn haddock_writer_drops_the_label_only_of_a_uri_like_pandoc() -> TestResult {
    let cases = [
        (link("u", "u"), "<u u>\n"),
        (link("#a", "#a"), "<#a #a>\n"),
        (link("a.html", "a.html"), "<a.html a.html>\n"),
        (link("www.a.b", "www.a.b"), "<www.a.b www.a.b>\n"),
        (link("foo:bar", "foo:bar"), "<foo:bar foo:bar>\n"),
        (link("mailto:a@b", "mailto:a@b"), "<mailto:a@b>\n"),
        (link("a@b", "mailto:a@b"), "<mailto:a@b a\\@b>\n"),
        (link("http://a.b", "http://a.b"), "<http://a.b>\n"),
        (link("urn:a", "urn:a"), "<urn:a>\n"),
        (link("a", "http://a.b"), "<http://a.b a>\n"),
        (
            link("mailto:a b", "mailto:a b"),
            "<mailto:a b mailto:a b>\n",
        ),
        (link("mailto:a b", "mailto:a%20b"), "<mailto:a%20b>\n"),
        (link("http://a b", "http://a%20b"), "<http://a%20b>\n"),
        (
            link("http://a.b/%zz", "http://a.b/%zz"),
            "<http://a.b/%zz http:\\/\\/a.b\\/%zz>\n",
        ),
        (
            link("http://a.b/#a#b", "http://a.b/#a#b"),
            "<http://a.b/#a#b http:\\/\\/a.b\\/#a#b>\n",
        ),
        (
            link_with(
                vec![Inline::Str("http:".into()), Inline::Str("//a.b".into())],
                "http://a.b",
            ),
            "<http://a.b http:\\/\\/a.b>\n",
        ),
        (
            link_with(
                vec![Inline::Span(Box::new((
                    Attr::default(),
                    vec![Inline::Str("http://a.b".into())],
                )))],
                "http://a.b",
            ),
            "<http://a.b http:\\/\\/a.b>\n",
        ),
    ];
    for (block, expected) in cases {
        assert_eq!(write("haddock", vec![block])?, expected);
    }
    Ok(())
}
