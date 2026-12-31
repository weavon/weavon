//! The Pandoc oracle gave each expected document.

use weavon_ast::{Attr, Block, Inline, Target};
use weavon_core::Context;

use super::read;

/// Checks that `input` is the text `before`, a link to `url` with the label
/// `label`, and the text `after`.
fn check(input: &str, before: &str, (label, url): (&str, &str), after: &str) {
    let text = |text: &str| (!text.is_empty()).then(|| Inline::Str(text.into()));
    let link = Inline::link(
        Attr::default(),
        vec![Inline::Str(label.into())],
        Target::new(url, ""),
    );
    let expected = text(before)
        .into_iter()
        .chain([link])
        .chain(text(after))
        .collect();
    let doc = read(input, &mut Context::pure()).expect("read");
    assert_eq!(doc.blocks, vec![Block::Para(expected)], "{input}");
}

#[test]
fn a_bare_uri_ends_before_the_mark_that_closes_the_text_around_it() {
    let uri = "http://example.org/x";
    for (input, before, after) in [
        ("[http://example.org/x]", "[", "]"),
        ("'http://example.org/x'", "'", "'"),
        ("{http://example.org/x}.", "{", "}."),
        ("(http://example.org/x).", "(", ")."),
        ("http://example.org/x*", "", "*"),
        ("http://example.org/x\u{2026}", "", "\u{2026}"),
    ] {
        check(input, before, (uri, uri), after);
    }
    for uri in [
        "http://example.org/x's",
        "http://example.org/a_(b)",
        "http://example.org/a*b",
    ] {
        check(uri, "", (uri, uri), "");
    }
}

#[test]
fn each_known_scheme_starts_a_bare_uri() {
    for uri in [
        "ssh://git@example.org/x.git",
        "git://example.org/x.git",
        "sftp://example.org/x",
        "doi:10.1000/182",
        "urn:isbn:0451450523",
        "HTTP://EXAMPLE.ORG",
    ] {
        check(uri, "", (uri, uri), "");
    }
}

#[test]
fn the_target_of_a_bare_uri_has_percent_escapes() {
    check(
        "http://example.org/{v}/[a]|b",
        "",
        (
            "http://example.org/{v}/[a]|b",
            "http://example.org/%7Bv%7D/%5Ba%5D%7Cb",
        ),
        "",
    );
}

#[test]
fn bare_links_respect_word_boundaries() {
    for input in [
        "foo.ssh://host",
        "word.doi:10.1000/182",
        "foo.git://x",
        "a.sftp://host",
        "x.http://a",
        "word.https://x",
        "...ssh://host",
    ] {
        let doc = read(input, &mut Context::pure()).unwrap();
        assert_eq!(
            doc.blocks,
            [Block::Para(vec![Inline::Str(input.into())])],
            "{input}"
        );
    }
    let uri = "ssh://host";
    check("(ssh://host)", "(", (uri, uri), ")");
    let doc = read("go. ssh://host", &mut Context::pure()).unwrap();
    assert_eq!(
        doc.blocks,
        [Block::Para(vec![
            Inline::Str("go.".into()),
            Inline::Space,
            Inline::link(
                Attr::default(),
                vec![Inline::Str(uri.into())],
                Target::new(uri, "")
            ),
        ])]
    );
}
