//! In Pandoc mode, superscript and subscript text wraps like other text,
//! as in <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->. Native mode keeps it on one line, because its spaces
//! are written as U+00A0.

include!("../../weavon-native/tests/shared/table.rs");

mod support;

use support::{DIALECTS, from_html, write};
use weavon_core::WrapOption;

#[test]
fn pandoc_mode_wraps_inside_superscript_and_subscript() {
    for (html, expected) in rows! {
        "<p>xx <sup>aaa bbb ccc ddd eee fff ggg hhh</sup> yy zz ww</p>"
            => "xx ^aaa bbb ccc ddd\neee fff ggg hhh^ yy\nzz ww\n";
        "<p>xx <sub>aaa bbb ccc ddd eee fff ggg hhh</sub> yy zz ww</p>"
            => "xx ~aaa bbb ccc ddd\neee fff ggg hhh~ yy\nzz ww\n";
    } {
        let doc = from_html(html);
        for format in DIALECTS {
            assert_eq!(write(&doc, format, WrapOption::WrapAuto, false), expected);
        }
    }
}

#[test]
fn native_mode_keeps_superscript_on_one_line() {
    let doc = from_html("<p>xx <sup>aaa bbb ccc ddd</sup> yy</p>");
    let output = write(&doc, "asciidoc", WrapOption::WrapAuto, true);
    assert!(
        output
            .lines()
            .any(|line| line.contains("^aaa\u{a0}bbb\u{a0}ccc\u{a0}ddd^")),
        "{output:?}"
    );
}
