//! Choosing between constrained (`*`, `_`, `#`) and unconstrained (`**`,
//! `__`, `##`) markup.
//!
//! Pandoc mode pairs neighbours from left to right as <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> does.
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
            "x**s**_E_\n",
        ),
        (
            r#"Strong [Str "s"], Emph [Str "E"]"#,
            "**s**__E__\n",
            "**s**_E_\n",
        ),
        (
            r#"Strong [Str "s"], Strong [Str "t"], Strong [Str "u"]"#,
            "**s****t***u*\n",
            "**s****t****u**\n",
        ),
        (
            r#"Str "x", Superscript [Str "s"], Span ("q",[],[]) [Str "b"]"#,
            "x^s^[#q]#b#\n",
            "x^s^[#q]#b#\n",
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
        "x^a^[#q]#b#\n",
    );
    check(
        &from_html("<p>x<b>a</b><i>b</i></p>"),
        "x**a**_b_\n",
        "x**a**_b_\n",
    );
}

#[test]
fn pandoc_mode_links_and_images_separate_at_end_only() {
    for (inlines, pandoc, native) in [
        (
            r#"Link ("",[],[]) [Str "x"] ("http://a.com",""), Emph [Str "F"]"#,
            "http://a.com[x]_F_\n",
            "http://a.com[x]_F_\n",
        ),
        (
            r##"Link ("",[],[]) [Str "x"] ("#sec",""), Strong [Str "S"]"##,
            "link:#sec[x]*S*\n",
            "link:#sec[x]*S*\n",
        ),
        (
            r#"Link ("",[],[]) [Str "x"] ("foo.html",""), Span ("q",[],[]) [Str "Q"]"#,
            "link:foo.html[x][#q]#Q#\n",
            "link:foo.html[x][#q]#Q#\n",
        ),
        (
            r#"Link ("",[],[]) [Str "http://a.com"] ("http://a.com",""), Emph [Str "F"]"#,
            "http://a.com_F_\n",
            "http://a.com__F__\n",
        ),
        (
            r#"Link ("",[],[]) [Str "a@b.com"] ("mailto:a@b.com",""), Strong [Str "S"]"#,
            "a@b.com*S*\n",
            "a@b.com**S**\n",
        ),
        (
            r#"Link ("",[],[]) [Str "http://a.com"] ("http://a.com",""), Str "a", Emph [Str "F"]"#,
            "http://a.coma__F__\n",
            "http://a.coma__F__\n",
        ),
        (
            r#"Link ("",[],[]) [Str "x"] ("http://a.com",""), Str "a", Emph [Str "F"]"#,
            "http://a.com[x]a__F__\n",
            "http://a.com[x]a__F__\n",
        ),
        (
            r#"Emph [Str "E"], Link ("",[],[]) [Str "x"] ("http://a.com",""), Emph [Str "F"]"#,
            "__E__http://a.com[x]_F_\n",
            "__E__http://a.com[x]_F_\n",
        ),
        (
            r#"Image ("",[],[]) [Str "x"] ("a.png",""), Emph [Str "F"]"#,
            "image:a.png[x]_F_\n",
            "image:a.png[x]_F_\n",
        ),
        (
            r#"Image ("",[],[]) [Str "x"] ("a.png",""), Strong [Str "S"]"#,
            "image:a.png[x]*S*\n",
            "image:a.png[x]*S*\n",
        ),
        (
            r#"Image ("",[],[]) [Str "x"] ("a.png",""), Str "a", Emph [Str "F"]"#,
            "image:a.png[x]a__F__\n",
            "image:a.png[x]a__F__\n",
        ),
        (
            r#"Emph [Str "E"], Image ("",[],[]) [Str "x"] ("a.png",""), Emph [Str "F"]"#,
            "__E__image:a.png[x]_F_\n",
            "__E__image:a.png[x]_F_\n",
        ),
    ] {
        check(&from_native(inlines), pandoc, native);
    }
}

#[test]
fn pandoc_mode_uses_unicode_15_1_punctuation() {
    for (inlines, pandoc, native) in [
        (
            r#"Str "a\70612\&", Emph [Str "F"]"#,
            "a\u{113d4}__F__\n",
            "a\u{113d4}_F_\n",
        ),
        (
            r#"Str "a\70612\&", Str "b", Str "c", Emph [Str "F"]"#,
            "a\u{113d4}bc__F__\n",
            "a\u{113d4}bc__F__\n",
        ),
        (
            r#"Str "a\6990\&", Emph [Str "F"]"#,
            "a\u{1b4e}__F__\n",
            "a\u{1b4e}_F_\n",
        ),
    ] {
        check(&from_native(inlines), pandoc, native);
    }
}
