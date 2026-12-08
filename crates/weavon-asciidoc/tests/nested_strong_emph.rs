//! Emphasis around strong nested more than one level deep. Pandoc 3.14
//! writes emphasis around strong as strong around emphasis, and then writes
//! that new emphasis the same way, so the swap repeats at every level.

mod support;

use support::{check, from_html, from_native};
use weavon_core::WrapOption;

#[test]
fn emphasis_around_two_levels_of_strong() {
    for (html, expected) in [
        (
            "<p>x <i><b><strong>y</strong></b></i> z</p>",
            "x **_y_** z\n",
        ),
        ("<p>x<i><b><strong>y</strong></b></i>z</p>", "x***_y_***z\n"),
    ] {
        check(&from_html(html), WrapOption::WrapNone, expected);
    }
}

#[test]
fn the_swap_reaches_emphasis_further_in() {
    check(
        &from_html("<p>x <i><b><strong><em>y</em></strong></b></i> z</p>"),
        WrapOption::WrapNone,
        "x **__y__** z\n",
    );
}

#[test]
fn single_level_swaps_are_unchanged() {
    let doc = from_native(r#"Str "x", Emph [Strong [Emph [Strong [Str "y"]]]]"#);
    check(&doc, WrapOption::WrapNone, "x**_*_y_*_**\n");
}
