//! Hand-written tests. `tools/regressions.py` does not write this file.

use super::*;

#[test]
fn code_in_a_table_makes_a_frame_fragile() {
    let input = r###"{"pandoc-api-version": [1, 23, 1, 2], "meta": {}, "blocks": [{"t": "Header", "c": [1, ["t", [], []], [{"t": "Str", "c": "T"}]]}, {"t": "Para", "c": [{"t": "Str", "c": "text"}]}, {"t": "Table", "c": [["", [], []], [null, []], [[{"t": "AlignDefault"}, {"t": "ColWidthDefault"}]], [["", [], []], [[["", [], []], [[["", [], []], {"t": "AlignDefault"}, 1, 1, [{"t": "Plain", "c": [{"t": "Str", "c": "a"}]}]]]]]], [[["", [], []], 0, [], [[["", [], []], [[["", [], []], {"t": "AlignDefault"}, 1, 1, [{"t": "Plain", "c": [{"t": "Code", "c": [["", [], []], "b"]}]}]]]]]]], [["", [], []], []]]}]}"###;
    let expected = r###"\begin{frame}[fragile]{T}
\protect\phantomsection\label{t}
text

{\def\LTcaptype{none} % do not increment counter
\begin{longtable}[]{@{}l@{}}
\toprule\noalign{}
a \\
\midrule\noalign{}
\endhead
\texttt{b} \\
\bottomrule\noalign{}
\end{longtable}
}
\end{frame}"###;
    assert_eq!(render(input, "beamer", |_| {}), expected);
}

#[test]
fn math_display_environments_get_own_lines_and_trim() {
    let input = r###"{"pandoc-api-version": [1, 23, 1, 2], "meta": {}, "blocks": [{"t": "Para", "c": [{"t": "Str", "c": "a"}, {"t": "Space"}, {"t": "Math", "c": [{"t": "DisplayMath"}, "\\begin{equation}\nx\n\\end{equation}"]}, {"t": "Space"}, {"t": "Str", "c": "b"}]}, {"t": "Para", "c": [{"t": "Math", "c": [{"t": "DisplayMath"}, " \\begin{align*} a &= b \\end{align*} "]}]}, {"t": "Para", "c": [{"t": "Str", "c": "q"}, {"t": "Space"}, {"t": "Math", "c": [{"t": "InlineMath"}, "\\begin{equation}y\\end{equation}"]}, {"t": "Space"}, {"t": "Str", "c": "r"}]}]}"###;
    let expected = "a\n\\begin{equation}\nx\n\\end{equation}\nb\n\n\\begin{align*} a &= b \\end{align*}\n\nq\n\\begin{equation}y\\end{equation}\nr";
    assert_eq!(render(input, "latex", |_| {}), expected);
}

#[test]
fn empty_word_between_spaces() {
    let input = r###"{"pandoc-api-version": [1, 23, 1], "meta": {}, "blocks": [{"t": "Para", "c": [{"t": "Str", "c": "a"}, {"t": "Space"}, {"t": "Str", "c": ""}, {"t": "Space"}, {"t": "Str", "c": "b"}]}]}"###;
    let body = "$body$\nz";
    assert_eq!(
        render(input, "latex", |options| {
            options.template = Template::compile("t", body, 8, &mut |_| Err(())).ok();
        }),
        "a b\nz"
    );
    assert_eq!(
        render(input, "beamer", |_| {}),
        "\\begin{frame}\na b\n\\end{frame}"
    );
}

#[test]
fn a_template_places_a_body_that_wraps_or_starts_with_a_break() {
    let raw = r###"{"t": "RawBlock", "c": ["latex", "\n\\x"]}"###;
    let para = r###"{"t": "Para", "c": [{"t": "Str", "c": "one"}, {"t": "Space"}, {"t": "Str", "c": "two"}, {"t": "Space"}, {"t": "Str", "c": "three"}, {"t": "Space"}, {"t": "Str", "c": "four"}, {"t": "Space"}, {"t": "Str", "c": "five"}, {"t": "Space"}, {"t": "Str", "c": "six"}]}"###;
    for (blocks, template, expected) in [
        (
            vec![raw, para],
            "T\n\n$body$ z",
            "T\n\n\n\\x\n\none two three four\nfive six z",
        ),
        (
            vec![para, raw],
            "T\n$body$\nz",
            "T\none two three four\nfive six\n\n\\x\nz",
        ),
        (
            vec![para],
            "Title $body$ z",
            "Title one two three\nfour five six z",
        ),
        (vec![para], "$body$\nz", "one two three four\nfive six\nz"),
        (
            vec![para],
            "T\n$body$-seven-eight-nine",
            "T\none two three four\nfive\nsix-seven-eight-nine",
        ),
    ] {
        let input = format!(
            r#"{{"pandoc-api-version": [1, 23, 1], "meta": {{}}, "blocks": [{}]}}"#,
            blocks.join(", ")
        );
        let output = render(&input, "latex", |options| {
            options.columns = 20;
            options.template = Template::compile("t", template, 8, &mut |_| Err(())).ok();
        });
        assert_eq!(output, expected, "{template:?}");
    }
}

#[test]
fn a_line_break_after_a_note_with_a_table_depends_on_the_last_cell() {
    for (last_cell, line_break) in [
        (r#"{"t": "Str", "c": "q"}"#, "}\\\\\nb"),
        (
            r#"{"t": "Code", "c": [["", [], []], "c"]}"#,
            "}\\strut \\\\\nb",
        ),
        ("", "}\\strut \\\\\nb"),
    ] {
        let cell = |inlines: &str| {
            format!(
                r#"[["", [], []], {{"t": "AlignDefault"}}, 1, 1, [{{"t": "Plain", "c": [{inlines}]}}]]"#
            )
        };
        let column = r#"[{"t": "AlignDefault"}, {"t": "ColWidthDefault"}]"#;
        let word = cell(r#"{"t": "Str", "c": "a"}"#);
        let input = format!(
            r#"{{"pandoc-api-version": [1, 23, 1], "meta": {{}}, "blocks": [{{"t": "Para", "c": [{{"t": "Note", "c": [{{"t": "Table", "c": [["", [], []], [null, []], [{column}, {column}], [["", [], []], [[["", [], []], [{word}, {word}]]]], [[["", [], []], 0, [], [[["", [], []], [{word}, {}]]]]], [["", [], []], []]]}}]}}, {{"t": "LineBreak"}}, {{"t": "Str", "c": "b"}}]}}]}}"#,
            cell(last_cell)
        );
        for format in ["latex", "beamer"] {
            let output = render(&input, format, |_| {});
            assert!(output.contains(line_break), "{format}: {output}");
        }
    }
}
