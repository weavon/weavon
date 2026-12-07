//! Choosing between constrained (`*`, `_`, `#`) and unconstrained (`**`,
//! `__`, `##`) markup.
//!
//! Pandoc mode pairs neighbours from left to right as Pandoc 3.14 does.
//! Native mode keeps Weavon's rule, which looks at both neighbours of each
//! item. Pandoc's pairing can leave a constrained mark next to a word, as
//! in `ab_F_`, and Asciidoctor then prints the underscores.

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
fn pandoc_mode_pairs_left_to_right() {
    for (inlines, pandoc, native) in [
        (
            r#"Str "x", Strong [Str "s"], Emph [Str "E"]"#,
            "x**s**_E_\n",
            "x**s**__E__\n",
        ),
        (
            r#"Strong [Str "s"], Emph [Str "E"]"#,
            "**s**__E__\n",
            "**s**__E__\n",
        ),
        (
            r#"Strong [Str "s"], Strong [Str "t"], Strong [Str "u"]"#,
            "**s****t***u*\n",
            "**s****t****u**\n",
        ),
        (
            r#"Str "x", Superscript [Str "s"], Span ("q",[],[]) [Str "b"]"#,
            "x^s^[#q]#b#\n",
            "x^s^[#q]##b##\n",
        ),
    ] {
        check(&from_native(inlines), pandoc, native);
    }
}

#[test]
fn native_mode_never_leaves_a_constrained_mark_next_to_a_word() {
    for (inlines, pandoc, native) in [
        (
            r#"Emph [Str "E"], Str "a", Emph [Str "F"]"#,
            "__E__a_F_\n",
            "__E__a__F__\n",
        ),
        (
            r#"Str "a", Str "b", Emph [Str "F"]"#,
            "ab_F_\n",
            "ab__F__\n",
        ),
        (
            r#"Emph [Str "E"], Str ".a", Emph [Str "F"]"#,
            "_E_.a_F_\n",
            "_E_.a__F__\n",
        ),
    ] {
        check(&from_native(inlines), pandoc, native);
    }
}

#[test]
fn pandoc_mode_classifies_the_facing_character() {
    for (inlines, pandoc, native) in [
        (r#"Str "a$", Emph [Str "F"]"#, "a$__F__\n", "a$_F_\n"),
        (
            r#"Str "a\8364", Emph [Str "F"]"#,
            "a\u{20ac}__F__\n",
            "a\u{20ac}_F_\n",
        ),
        (r#"Str "", Emph [Str "F"]"#, "__F__\n", "_F_\n"),
        (r#"Str "a_", Emph [Str "F"]"#, "a++_++_F_\n", "a++_++_F_\n"),
        (
            r#"Str "a\12288", Emph [Str "F"]"#,
            "a\u{3000}_F_\n",
            "a\u{3000}_F_\n",
        ),
        (
            r#"Emph [Str "E"], Str "a.", Emph [Str "F"]"#,
            "__E__a._F_\n",
            "__E__a._F_\n",
        ),
    ] {
        check(&from_native(inlines), pandoc, native);
    }
}

#[test]
fn html_after_a_superscript() {
    check(
        &from_html("<p>x<sup>a</sup><span id=\"q\">b</span></p>"),
        "x^a^[#q]#b#\n",
        "x^a^[#q]##b##\n",
    );
    check(
        &from_html("<p>x<b>a</b><i>b</i></p>"),
        "x**a**_b_\n",
        "x**a**__b__\n",
    );
}
