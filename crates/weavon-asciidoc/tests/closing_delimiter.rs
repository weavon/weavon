//! Where the closing delimiter goes when formatted text ends in a hard
//! break or a space.
//!
//! Both modes put the delimiter before a trailing space, as Pandoc 3.14
//! does: `**a** y`. Before a trailing hard break, Pandoc mode also puts the
//! delimiter first, `**a +**`, and Asciidoctor then prints ` +` literally
//! and loses the break. Native mode keeps the break at the end of the
//! line, `**a +` and then `**`, which Asciidoctor renders as bold text
//! with a line break.

mod support;

use support::{DIALECTS, from_html, from_native, write};
use weavon_ast::Pandoc;
use weavon_core::WrapOption;

fn check(doc: &Pandoc, pandoc: &str, native: &str) {
    for format in DIALECTS {
        assert_eq!(
            write(doc, format, WrapOption::WrapNone, false),
            pandoc,
            "{format}"
        );
        assert_eq!(
            write(doc, format, WrapOption::WrapNone, true),
            native,
            "{format}"
        );
    }
}

#[test]
fn trailing_break_or_space_in_strong() {
    for (inlines, pandoc, native) in [
        (
            r#"Str "x", Strong [Str "a", LineBreak], Str "y""#,
            "x**a +**\ny\n",
            "x**a +\n**y\n",
        ),
        (
            r#"Str "x", Strong [Str "a", LineBreak, Space], Str "y""#,
            "x**a +**\ny\n",
            "x**a +\n**y\n",
        ),
        (
            r#"Str "x", Strong [Str "a", Space], Str "y""#,
            "x**a** y\n",
            "x**a** y\n",
        ),
        (
            r#"Str "x", Strong [Str "a", Strong [Str "b", LineBreak]], Str "y""#,
            "x**a**b +****\ny\n",
            "x**a**b +\n****y\n",
        ),
    ] {
        check(&from_native(inlines), pandoc, native);
    }
}

#[test]
fn every_formatting_delimiter_moves_in_pandoc_mode() {
    for (html, pandoc, native) in [
        (
            "<p>x<b><br><br></b>y</p>",
            "x** +\n +**\ny\n",
            "x** +\n +\n**y\n",
        ),
        (
            "<p>x<s>a<br></s>y</p>",
            "x[line-through]#a +#\ny\n",
            "x[line-through]#a +\n#y\n",
        ),
        (
            "<p>x<u>a<br></u>y</p>",
            "x[.underline]#a +#\ny\n",
            "x[.underline]#a +\n#y\n",
        ),
        (
            "<p>x<span class=\"smallcaps\">a<br></span>y</p>",
            "x[smallcaps]#a +#\ny\n",
            "x[smallcaps]#a +\n#y\n",
        ),
    ] {
        check(&from_html(html), pandoc, native);
    }
}

/// Native superscript spacing is covered by `sup_sub_hard_break.rs`.
#[test]
fn superscript_and_subscript_close_first_in_pandoc_mode() {
    for (html, pandoc) in [
        ("<p>x<sup><br></sup>y</p>", "x^ +^\ny\n"),
        ("<p>x<sub>a<br></sub> y</p>", "x~a +~\ny\n"),
        ("<p>x<sup><b>a<br></b></sup>y</p>", "x^*a +*^\ny\n"),
    ] {
        let doc = from_html(html);
        for format in DIALECTS {
            assert_eq!(
                write(&doc, format, WrapOption::WrapNone, false),
                pandoc,
                "{format}"
            );
        }
    }
}

#[test]
fn spans_quotes_and_links_keep_the_break_first_in_both_modes() {
    for (html, expected) in [
        (
            "<p>x<span class=\"c\">a<br></span>y</p>",
            "x[.c]##a +\n##y\n",
        ),
        ("<p>x<mark>a<br></mark>y</p>", "x##a +\n##y\n"),
        ("<p>x<a href=\"foo\">a<br></a>y</p>", "xlink:foo[a +\n]y\n"),
    ] {
        check(&from_html(html), expected, expected);
    }
}
