//! `{empty}` before a paragraph whose text starts like an ordered list item.
//! <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> tests the first ten
//! characters of the unwrapped paragraph text for a number, a letter or a
//! roman numeral with `.`, `)` or `(…)`, and the blank after it. It escapes a
//! paragraph, also the first one of a list item and one in an `a|` table
//! cell, but no `Plain` block and no paragraph in a simple table cell.
//! Native mode also escapes a `Plain` block on its own lines, and any text
//! that Asciidoctor reads as an ordered list.

mod support;

use support::{DIALECTS, check, from_html, from_native, from_native_block, write};
use weavon_ast::Pandoc;
use weavon_core::WrapOption;

/// Checks every dialect, with one result for Pandoc mode and one for native
/// mode.
fn check_modes(doc: &Pandoc, compat: &str, native: &str) {
    for format in DIALECTS {
        for (is_native, expected) in [(false, compat), (true, native)] {
            assert_eq!(
                write(doc, format, WrapOption::WrapNone, is_native),
                expected,
                "{format}, native: {is_native}"
            );
        }
    }
}

#[test]
fn a_paragraph_that_starts_with_a_marker() {
    for (inlines, expected) in [
        (r#"Str "1.",Space,Str "x""#, "{empty}1. x\n"),
        (r#"Str "a.",Space,Str "x""#, "{empty}a. x\n"),
        (r#"Str "iv)",Space,Str "x""#, "{empty}iv) x\n"),
        (r#"Str "(B)",Space,Str "x""#, "{empty}(B) x\n"),
        (r#"Str "MCMXCIX.",Space,Str "x""#, "{empty}MCMXCIX. x\n"),
        (r#"Str "1.",SoftBreak,Str "x""#, "{empty}1. x\n"),
        (r#"Space,Str "1.",Space,Str "x""#, "{empty} 1. x\n"),
        (
            r#"Span ("",[],[]) [Str "1"],Str ".",Space,Str "x""#,
            "{empty}1. x\n",
        ),
    ] {
        check(&from_native(inlines), WrapOption::WrapNone, expected);
    }
}

#[test]
fn a_paragraph_that_only_looks_like_one() {
    for (inlines, expected) in [
        (r#"Str "IIIII.",Space,Str "x""#, "IIIII. x\n"),
        (r#"Str "1.""#, "1.\n"),
        (r#"Str "ivx.",Space,Str "x""#, "ivx. x\n"),
    ] {
        check(&from_native(inlines), WrapOption::WrapNone, expected);
    }
}

#[test]
fn native_mode_escapes_what_asciidoctor_reads_as_a_list() {
    for (inlines, compat) in [
        // An upper-case letter with a period needs two blanks in Pandoc.
        (r#"Str "A.",Space,Str "x""#, "A. x\n"),
        // The blank falls after the first ten characters.
        (r#"Str "123456789.",Space,Str "x""#, "123456789. x\n"),
        (r#"Str ".",Space,Str "x""#, ". x\n"),
    ] {
        check_modes(&from_native(inlines), compat, &format!("{{empty}}{compat}"));
    }
    check_modes(
        &from_native_block(r#"Plain [Str "1.",Space,Str "x"]"#),
        "1. x\n",
        "{empty}1. x\n",
    );
    check_modes(
        &from_html("<ul><li>a<div>1. x</div></li></ul>"),
        "* a\n+\n1. x\n",
        "* a\n+\n{empty}1. x\n",
    );
}

#[test]
fn native_mode_escapes_a_dash_that_asciidoctor_reads_as_a_bullet() {
    for (inlines, compat) in [
        (r#"Str "-",Space,Str "x""#, "- x\n"),
        (
            r#"Str "-",Space,Str "[x]",Space,Str "x""#,
            "- ++[++x++]++ x\n",
        ),
    ] {
        check_modes(&from_native(inlines), compat, &format!("{{empty}}{compat}"));
    }
    check_modes(
        &from_html("<ul><li>a<div>- x</div></li></ul>"),
        "* a\n+\n- x\n",
        "* a\n+\n{empty}- x\n",
    );
    for (doc, expected) in [
        (from_native(r#"Str "--",Space,Str "x""#), "-- x\n"),
        (from_native(r#"Str "-x""#), "-x\n"),
        (from_native(r#"Str "-""#), "-\n"),
        (from_html("<ul><li>- x</li></ul>"), "* - x\n"),
        (
            from_html("<table><tr><td>- x</td></tr></table>"),
            "[cols=\"\",]\n|===\n|- x\n|===\n",
        ),
    ] {
        check_modes(&doc, expected, expected);
    }
}

#[test]
fn native_mode_escapes_the_other_markers_of_asciidoctor() {
    for marker in ["Iv)", "xxxxxxxxx)", "......", "\u{2022}"] {
        let compat = format!("{marker} x\n");
        check_modes(
            &from_native(&format!(r#"Str "{marker}",Space,Str "x""#)),
            &compat,
            &format!("{{empty}}{compat}"),
        );
    }
    for (doc, expected) in [
        (
            from_native(r#"Str "\8226\8226",Space,Str "x""#),
            "\u{2022}\u{2022} x\n",
        ),
        (from_native(r#"Str "\8226x""#), "\u{2022}x\n"),
        (from_native(r#"Str "Ivy)",Space,Str "x""#), "Ivy) x\n"),
    ] {
        check_modes(&doc, expected, expected);
    }
}

#[test]
fn native_mode_escapes_a_description_list_delimiter() {
    for (inlines, compat, native) in [
        (
            r#"Str "term::",Space,Str "def""#,
            "term:: def\n",
            "term::{empty} def\n",
        ),
        (
            r#"Str "a",Space,Str "b;;",Space,Str "c""#,
            "a b;; c\n",
            "a b;;{empty} c\n",
        ),
        (
            r#"Str "x",Space,Str "::",Space,Str "y""#,
            "x :: y\n",
            "x ::{empty} y\n",
        ),
        (r#"Str "a::::""#, "a::::\n", "a::::{empty}\n"),
        (
            r#"Str "a:::",LineBreak,Str "b""#,
            "a::: +\nb\n",
            "a:::{empty} +\nb\n",
        ),
    ] {
        check_modes(&from_native(inlines), compat, native);
    }
    for (inlines, expected) in [
        (r#"Str "std::vector""#, "std::vector\n"),
        (r#"Str "a:",Space,Str "b""#, "a: b\n"),
        (r#"Str "a;""#, "a;\n"),
    ] {
        check_modes(&from_native(inlines), expected, expected);
    }
}

#[test]
fn simple_table_cells_and_tight_items_keep_their_text() {
    check(
        &from_html("<table><tr><td>1. Sing.</td><td>a. b</td></tr></table>"),
        WrapOption::WrapNone,
        "[cols=\",\",]\n|===\n|1. Sing. |a. b\n|===\n",
    );
    check(
        &from_html("<ul><li>1. x</li><li><p>a. y</p><p>b. z</p></li></ul>"),
        WrapOption::WrapNone,
        "* 1. x\n* {empty}a. y\n+\n{empty}b. z\n",
    );
}

#[test]
fn a_paragraph_in_an_asciidoc_cell() {
    check(
        &from_html("<table><tr><td><p>y</p><p>1. x</p></td></tr></table>"),
        WrapOption::WrapNone,
        "[width=\"100%\",cols=\"100%\",]\n|===\na|\ny\n\n{empty}1. x\n\n|===\n",
    );
}
