//! Strong goes outside emphasis, as in <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->. Asciidoctor does not
//! parse `_*y*_` as bold, because a constrained `*` cannot follow `_`.

mod support;

use support::{DIALECTS, check, from_html, write};
use weavon_core::WrapOption;

#[test]
fn strong_goes_outside_emphasis() {
    for (html, expected) in [
        ("<p>a <i><b>y</b></i> b</p>", "a *_y_* b\n"),
        ("<p>a<i><b>y</b></i>b</p>", "a**_y_**b\n"),
        ("<p>a <b><i>x</i></b> b</p>", "a *_x_* b\n"),
    ] {
        check(&from_html(html), WrapOption::WrapNone, expected);
    }
}

/// Inside `_`, Asciidoctor reads only the unconstrained `**`. Pandoc mode
/// keeps Pandoc's bytes.
#[test]
fn strong_at_the_start_of_emphasis() {
    let doc = from_html("<p><i><b>y</b> z</i></p>");
    for format in DIALECTS {
        assert_eq!(
            write(&doc, format, WrapOption::WrapNone, false),
            "_*y* z_\n"
        );
        assert_eq!(
            write(&doc, format, WrapOption::WrapNone, true),
            "_**y** z_\n"
        );
    }
}
