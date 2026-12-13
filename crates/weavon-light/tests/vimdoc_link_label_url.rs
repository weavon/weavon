//! Checks that the Vimdoc writer writes a link whose label equals its URL as
//! a bare URL only when the URL has a known scheme.

use weavon_ast::{Attr, Block, Inline, Meta, Pandoc, Target};
use weavon_core::{Context, WriterOptions};

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

fn write(blocks: Vec<Block>) -> TestResult<String> {
    let doc = Pandoc {
        meta: Meta::default(),
        blocks,
    };
    let writer = weavon_light::writer("vimdoc").ok_or("Missing writer.")?;
    let output = writer.write(&doc, &WriterOptions::default(), &mut Context::pure())?;
    let mut text = String::from_utf8(output.into_bytes())?;
    if !text.ends_with('\n') {
        text.push('\n');
    }
    Ok(text)
}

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
        assert_eq!(write(vec![link(url, url)])?, format!("{url} {url}\n"));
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
        assert_eq!(write(vec![link(url, url)])?, format!("{url}\n"));
    }
    assert_eq!(write(vec![link("a@b.c", "mailto:a@b.c")])?, "a@b.c\n");
    assert_eq!(write(vec![link("x", "http://a.b")])?, "x http://a.b\n");
    Ok(())
}
