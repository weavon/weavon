//! The Pandoc oracle gave each expected text.

use weavon_ast::{Attr, Block, Inline, Target};
use weavon_core::WriterOptions;

use super::write;

fn s(text: &str) -> Inline {
    Inline::Str(text.into())
}

fn link(label: Vec<Inline>) -> Inline {
    Inline::link(Attr::default(), label, Target::new("u", ""))
}

fn image(label: Vec<Inline>, url: &str) -> Inline {
    Inline::image(Attr::default(), label, Target::new(url, ""))
}

fn para(inlines: Vec<Inline>) -> Vec<Block> {
    vec![Block::Para(inlines)]
}

#[test]
fn a_label_is_inline_text_without_emphasis() {
    let icon = || image(vec![s("i")], "i.png");
    for (inline, expected) in rows! {
        link(ast! { "a_" "b" }) => "`a\\_b <u>`__\n";
        link(ast! { "a" Code "x_" }) => "`a\\ ``x_`` <u>`__\n";
        link(ast! { "a" Emph["b"] "c" }) => "`a\\ b\\ c <u>`__\n";
        link(ast! { Span[Emph["a"]] }) => "`*a* <u>`__\n";
        link(ast! { "a" LineBreak "b" }) => "`a\nb <u>`__\n";
        link(ast! { Emph["x" icon()] }) => "`x\\ i <u>`__\n";
        link(ast! { "x" icon() }) => "`x\\ |i| <u>`__\n\n.. |i| image:: i.png\n";
        link(ast! { _ }) => "` <u>`__\n";
        link(ast! { _ "a" }) => "`a <u>`__\n";
        link(ast! { Emph[_ "a"] }) => "`a <u>`__\n";
        link(ast! { " a " }) => "` a  <u>`__\n";
        image(ast! { "a_" "b" }, "u") => "|a\\_b|\n\n.. |a\\_b| image:: u\n";
        image(ast! { "x" icon() }, "u") => "|x\\ i|\n\n.. |x\\ i| image:: u\n";
        image(ast! { Span[icon()] }, "u") => "||i||\n\n.. ||i|| image:: u\n.. |i| image:: i.png\n";
        image(ast! { _ }, "u") => "|image1|\n\n.. |image1| image:: u\n";
        image(ast! { "a" Emph["b" _] }, "u") => "|a\\ b|\n\n.. |a\\ b| image:: u\n";
    } {
        let text = format!("{inline:?}");
        assert_eq!(
            write(para(vec![inline]), &WriterOptions::default()),
            expected,
            "{text}"
        );
    }
}

#[test]
fn a_reference_link_repeats_its_label() {
    let mut options = WriterOptions::default();
    options.reference_links = true;
    for (label, expected) in rows! {
        ast! { "a_" "b" } => "`a\\_b`_\n\n.. _a\\_b: u";
        ast! { "a:b" } => "`a:b`_\n\n.. _`a:b`: u";
        ast! { Math InlineMath "x" } => "`:math:`x``_\n\n.. _`:math:`x``: u";
        ast! { Subscript["x"] } => "`x`_\n\n.. _x: u";
    } {
        assert_eq!(write(para(vec![link(label)]), &options), expected);
    }
}

#[test]
fn an_image_name_wraps_in_text_but_not_in_its_definition() {
    let mut options = WriterOptions::default();
    options.columns = 12;
    let words = ast! { "aaaa" _ "bbbb" _ "cccc" _ "dddd" };
    let inlines = ast! { "xx" _ image(words, "u") _ "yy" };
    assert_eq!(
        write(para(inlines), &options),
        "xx |aaaa\nbbbb cccc\ndddd| yy\n\n.. |aaaa bbbb cccc dddd| image:: u\n"
    );
}

#[test]
fn a_link_is_bare_when_its_label_is_its_uri() {
    let to = |label: Vec<Inline>, url: &str| {
        para(vec![Inline::link(
            Attr::default(),
            label,
            Target::new(url, ""),
        )])
    };
    for (label, url) in rows! {
        ast! { "http://x.org" } => "http://x.org";
        ast! { "HTTP://X.ORG" } => "HTTP://X.ORG";
        ast! { "http:x" } => "http:x";
        ast! { "http:" } => "http:";
        ast! { "http://" } => "http://";
        ast! { "http://x/a%20" } => "http://x/a%20";
        ast! { "http://x/é" } => "http://x/é";
        ast! { "http://x/a?b?c" } => "http://x/a?b?c";
        ast! { "ftp://a:b@c:21/d?e#f" } => "ftp://a:b@c:21/d?e#f";
        ast! { "a@b" } => "mailto:a@b";
        ast! { Emph[Strong["http://x.org"]] } => "http://x.org";
        ast! { _ "http://x.org" SoftBreak } => "http://x.org";
        ast! { "" "http://x.org" } => "http://x.org";
    } {
        let text = format!("{label:?}");
        let expected = format!("{}\n", url.strip_prefix("mailto:").unwrap_or(url));
        assert_eq!(
            write(to(label, url), &WriterOptions::default()),
            expected,
            "{text}"
        );
    }
    for (label, url) in rows! {
        ast! { "a" } => "a";
        ast! { "a.html" } => "a.html";
        ast! { "#a" } => "#a";
        ast! { "//x.org" } => "//x.org";
        ast! { "x:y" } => "x:y";
        ast! { "mailto:a@b" } => "mailto:a@b";
        ast! { "a b" } => "mailto:a b";
        ast! { "a@b" } => "MAILTO:a@b";
        ast! { "https://x.org/a b" } => "https://x.org/a b";
        ast! { "http://x/a%zz" } => "http://x/a%zz";
        ast! { "http://x/a{b" } => "http://x/a{b";
        ast! { "http://x/a#b#c" } => "http://x/a#b#c";
        ast! { "http://x:80a/" } => "http://x:80a/";
        ast! { "http://a@b@c/" } => "http://a@b@c/";
        ast! { "http://[::1]/" } => "http://[::1]/";
        ast! { "http://x" ".org" } => "http://x.org";
        ast! { Span["http://x.org"] } => "http://x.org";
        ast! { Code "http://x.org" } => "http://x.org";
    } {
        let text = format!("{label:?}");
        let out = write(to(label, url), &WriterOptions::default());
        assert!(
            out.starts_with('`') && out.ends_with(">`__\n"),
            "{text}: {out}"
        );
    }
}
