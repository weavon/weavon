//! Blocks that render empty in a list item.

include!("../../weavon-native/tests/shared/table.rs");

mod support;

use support::{DIALECTS, check, from_html, from_native_block as native, write};
use weavon_core::WrapOption;

#[test]
fn an_empty_paragraph_before_the_text_leaves_no_trace() {
    check(
        &native(r#"BulletList [[Plain [],Plain [Str "a"]],[Plain [Str "z"]]]"#),
        WrapOption::WrapNone,
        "* a\n* z\n",
    );
    check(
        &native(r#"OrderedList (1,Decimal,Period) [[Para [],Para [],Para [Str "a"]]]"#),
        WrapOption::WrapNone,
        "[arabic]\n. a\n",
    );
}

#[test]
fn display_math_alone_does_not_open_the_item() {
    let doc = native(r#"BulletList [[Plain [],Plain [Math DisplayMath "m"]]]"#);
    for native in [false, true] {
        assert_eq!(
            write(&doc, "asciidoctor", WrapOption::WrapNone, native),
            "* \n+\n[latexmath]\n++++\nm\n++++\n"
        );
    }
}

#[test]
fn nothing_follows_the_plus_of_an_empty_block() {
    let doc =
        from_html("<ul>\n<li>first<br>\n<div dir=\"rtl\"></div>\n</li>\n<li>second</li>\n</ul>");
    for format in DIALECTS {
        assert_eq!(
            write(&doc, format, WrapOption::WrapNone, false),
            "* first +\n+\n* second\n"
        );
    }
    let doc =
        native(r#"BulletList [[Plain [Str "a"],RawBlock (Format "html") "<x>",Plain [Str "b"]]]"#);
    for format in DIALECTS {
        assert_rows! { write(&doc, format, WrapOption::WrapNone):
            false => "* a\n+\n+\nb\n";
            true => "* a\n+\n\n+\nb\n";
        }
    }
}

#[test]
fn an_empty_paragraph_does_not_count_before_a_nested_list() {
    check(
        &native(r#"BulletList [[Para [],Para [Str "a"],BulletList [[Plain [Str "b"]]]]]"#),
        WrapOption::WrapNone,
        "* a\n** b\n",
    );
    check(
        &native(r#"BulletList [[Para [],Para [],BulletList [[Plain [Str "b"]]]]]"#),
        WrapOption::WrapNone,
        "* \n** b\n",
    );
    check(
        &native(
            r#"BulletList [[Para [],Para [Str "a"],Para [Str "c"],BulletList [[Plain [Str "b"]]]]]"#,
        ),
        WrapOption::WrapNone,
        "* a\n+\nc\n\n** b\n",
    );
}

#[test]
fn a_mark_after_an_empty_paragraph_is_not_a_checkbox() {
    check(
        &native(r#"BulletList [[Para [],Plain [Str "☐",Space,Str "a"]]]"#),
        WrapOption::WrapNone,
        "* ☐ a\n",
    );
}
