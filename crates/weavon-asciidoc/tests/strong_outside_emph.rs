//! Strong goes outside emphasis, as in Pandoc 3.14. Asciidoctor does not
//! parse `_*y*_` as bold, because a constrained `*` cannot follow `_`.

mod support;

use support::{check, from_html, from_native};
use weavon_core::WrapOption;

#[test]
fn strong_goes_outside_emphasis() {
    for (html, expected) in [
        ("<p>a <i><b>y</b></i> b</p>", "a *_y_* b\n"),
        ("<p>a<i><b>y</b></i>b</p>", "a**_y_**b\n"),
        ("<p>a <b><i>x</i></b> b</p>", "a *_x_* b\n"),
        ("<p><i><b>y</b> z</i></p>", "_*y* z_\n"),
    ] {
        check(&from_html(html), WrapOption::WrapNone, expected);
    }
}

#[test]
fn nested_pairs_swap_at_each_level() {
    let doc = from_native(r#"Str "x", Emph [Strong [Emph [Strong [Str "y"]]]]"#);
    check(&doc, WrapOption::WrapNone, "x**_*_y_*_**\n");
}
