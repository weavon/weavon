//! Emphasis around strong nested more than one level deep. <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->
//! writes emphasis around strong as strong around emphasis, and then writes
//! that new emphasis the same way, so the swap repeats at every level.
//!
//! Pandoc writes strong inside strong as a run of marks, `***y***`, which
//! Asciidoctor misparses. AsciiDoc shows two levels the same as one, so
//! native mode drops the inner level, and likewise for emphasis.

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
fn emphasis_around_two_levels_of_strong() {
    for (html, pandoc, native) in [
        (
            "<p>x <i><b><strong>y</strong></b></i> z</p>",
            "x **_y_** z\n",
            "x *_y_* z\n",
        ),
        (
            "<p>x<i><b><strong>y</strong></b></i>z</p>",
            "x***_y_***z\n",
            "x**_y_**z\n",
        ),
    ] {
        check(&from_html(html), pandoc, native);
    }
}

#[test]
fn the_swap_reaches_emphasis_further_in() {
    check(
        &from_html("<p>x <i><b><strong><em>y</em></strong></b></i> z</p>"),
        "x **__y__** z\n",
        "x *_y_* z\n",
    );
}

#[test]
fn single_level_swaps_are_unchanged_in_pandoc_mode() {
    let doc = from_native(r#"Str "x", Emph [Strong [Emph [Strong [Str "y"]]]]"#);
    check(&doc, "x**_*_y_*_**\n", "x**_y_**\n");
}

#[test]
fn native_mode_drops_the_inner_level() {
    for (html, pandoc, native) in [
        (
            "<p>x<b><strong>y</strong></b>z</p>",
            "x***y***z\n",
            "x**y**z\n",
        ),
        ("<p>x<i><em>y</em></i>z</p>", "x___y___z\n", "x__y__z\n"),
        (
            "<p>x<i><em>y</em>s</i>z</p>",
            "x____y__s__z\n",
            "x__ys__z\n",
        ),
    ] {
        check(&from_html(html), pandoc, native);
    }
}
