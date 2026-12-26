//! A `#` format inside another `#` format. Highlight, spans, strikeout,
//! underline and small caps all use `#`. Asciidoctor 2.0.26 replaces the
//! unconstrained `##` before the constrained `#`, so in native mode a `#`
//! inside a constrained `#` is unconstrained, and a `#` inside an
//! unconstrained `##` is constrained. An empty passthrough `pass:[]` keeps
//! the inner mark apart from the outer mark or a word character.
//! <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> writes the marks
//! next to each other, and compat mode keeps its bytes.

mod support;

use support::{DIALECTS, from_html, write};
use weavon_core::WrapOption;

fn check(html: &str, pandoc: &str, native: &str) {
    let doc = from_html(html);
    for format in DIALECTS {
        assert_eq!(
            write(&doc, format, WrapOption::WrapNone, false),
            pandoc,
            "{format} {html}"
        );
        assert_eq!(
            write(&doc, format, WrapOption::WrapNone, true),
            native,
            "{format} {html}"
        );
    }
}

#[test]
fn inside_an_unconstrained_mark() {
    for (html, pandoc, native) in [
        (
            "<p>x<s><mark>a</mark></s>y</p>",
            "x[line-through]##a##y\n",
            "x[line-through]##pass:[]#a#pass:[]##y\n",
        ),
        (
            "<p>x<s>b<u>a</u>c</s>y</p>",
            "x[line-through]#b[.underline]#a#c#y\n",
            "x[line-through]##bpass:[][.underline]#a#pass:[]c##y\n",
        ),
        (
            r#"<p>x<u><span class="smallcaps">a</span></u>y</p>"#,
            "x[.underline]#[smallcaps]#a##y\n",
            "x[.underline]##[smallcaps]#a#pass:[]##y\n",
        ),
    ] {
        check(html, pandoc, native);
    }
}

#[test]
fn inside_a_constrained_mark() {
    for (html, pandoc, native) in [
        (
            "<p>x <s><u>a</u></s> y</p>",
            "x [line-through]#[.underline]#a## y\n",
            "x [line-through]#[.underline]##a### y\n",
        ),
        (
            "<p>x <s><mark>a</mark></s> y</p>",
            "x [line-through]##a## y\n",
            "x [line-through]#{empty}##a### y\n",
        ),
        (
            "<p>x <s>b <u>a</u> c</s> y</p>",
            "x [line-through]#b [.underline]#a# c# y\n",
            "x [line-through]#b [.underline]##a## c# y\n",
        ),
    ] {
        check(html, pandoc, native);
    }
}

#[test]
fn a_trailing_break_goes_after_the_inner_mark() {
    check(
        "<p>x<s><u>a<br></u></s>y</p>",
        "x[line-through]#[.underline]#a +##\ny\n",
        "x[line-through]##[.underline]#a#pass:[] +\n##y\n",
    );
}
