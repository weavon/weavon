//! Checks that the Vimdoc writer writes a link whose label equals its URL as
//! a bare URL only when the URL has a known scheme.

use weavon_ast::{Attr, Block, Inline, Target};

use super::{TestResult, write};

fn link(label: &str, url: &str) -> Block {
    Block::Para(vec![Inline::Link(Box::new((
        Attr::default(),
        vec![Inline::Str(label.into())],
        Target {
            url: url.into(),
            title: "".into(),
        },
    )))])
}

#[test]
fn vimdoc_writer_repeats_url_without_known_scheme_like_pandoc() -> TestResult {
    for url in ["u", "a.txt", "www.a.b", "foo:bar", "#a", ":x"] {
        assert_eq!(
            write("vimdoc", vec![link(url, url)])?,
            format!("{url} {url}\n")
        );
    }
    Ok(())
}

#[test]
fn vimdoc_writer_keeps_bare_url_with_known_scheme() -> TestResult {
    for url in [
        "http://a.b",
        "HTTP://A.B",
        "ftp://a",
        "file:x",
        "tel:1",
        "urn:x",
    ] {
        assert_eq!(write("vimdoc", vec![link(url, url)])?, format!("{url}\n"));
    }
    assert_eq!(
        write("vimdoc", vec![link("a@b.c", "mailto:a@b.c")])?,
        "a@b.c\n"
    );
    assert_eq!(
        write("vimdoc", vec![link("x", "http://a.b")])?,
        "x http://a.b\n"
    );
    Ok(())
}
