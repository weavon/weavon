//! Native mode writes spaces in superscript and subscript as U+00A0, but
//! the space in a ` +` hard break must stay a plain space, or Asciidoctor
//! no longer sees the break.

mod support;

use support::{DIALECTS, from_native, write};
use weavon_core::WrapOption;

#[test]
fn native_mode_keeps_the_hard_break_marker() {
    let doc = from_native(
        r#"Str "x", Superscript [Str "a", Space, Str "b", LineBreak, Str "c", Space, Str "d"], Str "y""#,
    );
    for format in DIALECTS {
        assert_eq!(
            write(&doc, format, WrapOption::WrapNone, false),
            "x^a b +\nc d^y\n",
            "{format}"
        );
        assert_eq!(
            write(&doc, format, WrapOption::WrapNone, true),
            "x^a\u{a0}b +\nc\u{a0}d^y\n",
            "{format}"
        );
    }
}
