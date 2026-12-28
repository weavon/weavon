//! Markdown restrictions on Beamer overlays in raw TeX commands.

use std::borrow::Cow;
use weavon_ast::slicing::SliceExt as _;
use weavon_ast::ucd;
use weavon_core::shared::is_haskell_alpha;
use weavon_core::shared::text_from;
use weavon_latex_reader::RawTex;
use weavon_markdown_core::block::Clock;

fn valid_overlay(body: &str) -> bool {
    if weavon_ast::is_name!(
        body,
        "beamer" | "handout" | "trans" | "article" | "second" | "presentation"
    ) {
        return true;
    }
    let mut has_nonletter = false;
    for c in body.chars() {
        if !ucd::is_letter(c) {
            if !ucd::is_number(c) && !matches!(c, ' ' | '\t' | '+' | '-' | ',' | ':' | '@' | '|') {
                return false;
            }
            has_nonletter = true;
        }
    }
    has_nonletter
}

/// The TeX scanner accepts any single-line angle group. Hide invalid openers
/// from the scanner. Each replacement keeps the original byte offsets.
fn overlay_input<'t>(text: &'t str, can_read: &mut dyn FnMut() -> bool) -> Option<Cow<'t, str>> {
    if !can_read() {
        return None;
    }
    crate::step(text.len());
    let mut input = Cow::Borrowed(text);
    for (open, _) in text.match_indices('<') {
        if !can_read() {
            return None;
        }
        let rest = text.at(open + 1..);
        if let Some(close) = rest.find(['<', '>', '\r', '\n'])
            && (rest.as_bytes().copy_at(close) == b'<'
                || (rest.as_bytes()[close] == b'>' && !valid_overlay(rest.at(..close))))
        {
            input.to_mut().replace_range(open..open + 1, "!");
        }
    }
    Some(input)
}

pub(super) fn parse_command(text: &str, can_read: &mut dyn FnMut() -> bool) -> Option<RawTex> {
    let input = overlay_input(text, can_read)?;
    let mut raw = weavon_latex_reader::raw_tex_inline_across_blank_lines_until(&input, can_read)?;
    if matches!(input, Cow::Owned(_)) {
        raw.text = text_from(text.get(..raw.len)?);
    }
    Some(raw)
}

fn prefix(text: &str, bytes: usize) -> &str {
    let mut end = bytes.min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text.at(..end)
}

pub(super) fn inline_command(text: &str) -> Option<RawTex> {
    if !text.strip_prefix('\\')?.starts_with(is_haskell_alpha) {
        return None;
    }
    let short = prefix(text, 64);
    let raw = parse_command(short, &mut || true);
    if short.len() == text.len() {
        return raw;
    }
    // A short window can end inside an overlay, even when the scanner
    // accepts the command before it. Look for its closer in the full window.
    let partial_overlay = short
        .rsplit_once('<')
        .is_some_and(|(_, tail)| !tail.contains(['>', '\r', '\n']));
    // The short window can also end inside an option, which the scanner
    // then leaves unread. The command stops before its `[`, and the
    // closer of the option can be in the full window.
    let partial_option = raw
        .as_ref()
        .is_some_and(|r| short.at(r.len..).starts_with('['));
    if !partial_overlay && !partial_option && raw.as_ref().is_some_and(|r| r.len < short.len()) {
        return raw;
    }
    let window = prefix(text, crate::inline::RAW_TEX_WINDOW);
    if window.contains('}')
        || partial_option
        || (partial_overlay && window.at(short.len()..).contains('>'))
    {
        parse_command(window, &mut || true)
    } else {
        raw
    }
}

pub(super) fn block_commands(text: &str, clock: &Clock) -> Option<(usize, usize)> {
    let can_read = &mut || clock.can_read();
    let input = overlay_input(text, can_read)?;
    let (end, raw) = weavon_latex_reader::raw_tex_block_until(&input, can_read)?;
    Some((end, raw.len()))
}

#[cfg(test)]
mod tests {
    use crate::tests::read_with;

    /// `expected` is the output of the oracle `pandoc -f markdown -t json`.
    #[test]
    fn raw_tex_ends_after_a_command_without_arguments() {
        for (input, expected) in [
            (
                "a \\bar{L} b\n",
                r#"{"pandoc-api-version":[1,24],"meta":{},"blocks":[{"t":"Para","c":[{"t":"Str","c":"a"},{"t":"Space"},{"t":"RawInline","c":["tex","\\bar"]},{"t":"Str","c":"{L}"},{"t":"Space"},{"t":"Str","c":"b"}]}]}"#,
            ),
            (
                "a \\bar[a]{L} \\bar*{L} \\bar {L} \\bar{}{L} \\bar{\\hat{L}} b\n",
                r#"{"pandoc-api-version":[1,24],"meta":{},"blocks":[{"t":"Para","c":[{"t":"Str","c":"a"},{"t":"Space"},{"t":"RawInline","c":["tex","\\bar"]},{"t":"Str","c":"[a]{L}"},{"t":"Space"},{"t":"RawInline","c":["tex","\\bar*"]},{"t":"Str","c":"{L}"},{"t":"Space"},{"t":"RawInline","c":["tex","\\bar "]},{"t":"Str","c":"{L}"},{"t":"Space"},{"t":"RawInline","c":["tex","\\bar{}"]},{"t":"Str","c":"{L}"},{"t":"Space"},{"t":"RawInline","c":["tex","\\bar"]},{"t":"Str","c":"{"},{"t":"RawInline","c":["tex","\\hat{L}"]},{"t":"Str","c":"}"},{"t":"Space"},{"t":"Str","c":"b"}]}]}"#,
            ),
            (
                "a \\ss{L} \\l[a]{L} \\LaTeX[a]{L} \\tiny[a]{L} \\footnotemark[1]{L} \\hat{L} b\n",
                r#"{"pandoc-api-version":[1,24],"meta":{},"blocks":[{"t":"Para","c":[{"t":"Str","c":"a"},{"t":"Space"},{"t":"RawInline","c":["tex","\\ss"]},{"t":"Str","c":"{L}"},{"t":"Space"},{"t":"RawInline","c":["tex","\\l"]},{"t":"Str","c":"[a]{L}"},{"t":"Space"},{"t":"RawInline","c":["tex","\\LaTeX"]},{"t":"Str","c":"[a]{L}"},{"t":"Space"},{"t":"RawInline","c":["tex","\\tiny"]},{"t":"Str","c":"[a]{L}"},{"t":"Space"},{"t":"RawInline","c":["tex","\\footnotemark[1]"]},{"t":"Str","c":"{L}"},{"t":"Space"},{"t":"RawInline","c":["tex","\\hat{L}"]},{"t":"Space"},{"t":"Str","c":"b"}]}]}"#,
            ),
        ] {
            let actual = weavon_ast::json::to_json(&read_with(input, "markdown"));
            assert_eq!(actual, expected, "input: {input:?}");
        }
    }

    /// `expected` is the output of the oracle `pandoc -f markdown -t json`
    /// for the input of issue #604 and its unknown-command variant. The
    /// option of the raw TeX command reads on to the `]` of a later
    /// paragraph, so the two paragraphs become one.
    #[test]
    fn raw_tex_option_reads_to_a_bracket_in_a_later_paragraph() {
        for (input, expected) in [
            (
                "a \\in [0,1) b\n\nnext ] para\n",
                r#"{"pandoc-api-version":[1,24],"meta":{},"blocks":[{"t":"Para","c":[{"t":"Str","c":"a"},{"t":"Space"},{"t":"RawInline","c":["tex","\\in [0,1) b\n\nnext ] "]},{"t":"Str","c":"para"}]}]}"#,
            ),
            (
                "a \\foo [x b\n\nnext ] para\n",
                r#"{"pandoc-api-version":[1,24],"meta":{},"blocks":[{"t":"Para","c":[{"t":"Str","c":"a"},{"t":"Space"},{"t":"RawInline","c":["tex","\\foo [x b\n\nnext ] "]},{"t":"Str","c":"para"}]}]}"#,
            ),
            // Without a `]` in a later paragraph, the command ends where
            // it did before, and the paragraphs stay apart.
            (
                "a \\in [0,1) b\n\nnext para\n",
                r#"{"pandoc-api-version":[1,24],"meta":{},"blocks":[{"t":"Para","c":[{"t":"Str","c":"a"},{"t":"Space"},{"t":"RawInline","c":["tex","\\in "]},{"t":"Str","c":"[0,1)"},{"t":"Space"},{"t":"Str","c":"b"}]},{"t":"Para","c":[{"t":"Str","c":"next"},{"t":"Space"},{"t":"Str","c":"para"}]}]}"#,
            ),
        ] {
            let actual = weavon_ast::json::to_json(&read_with(input, "markdown"));
            assert_eq!(actual, expected, "input: {input:?}");
        }
    }

    /// `expected` is the output of the oracle `pandoc -f markdown -t json`.
    /// The first `]` that is not in a brace group or a comment ends the
    /// option.
    #[test]
    fn raw_tex_option_ends_at_its_first_bracket() {
        for (input, expected) in [
            (
                "a \\foo[x [y] b\n\nnext ] para\n",
                r#"{"pandoc-api-version":[1,24],"meta":{},"blocks":[{"t":"Para","c":[{"t":"Str","c":"a"},{"t":"Space"},{"t":"RawInline","c":["tex","\\foo[x [y] "]},{"t":"Str","c":"b"}]},{"t":"Para","c":[{"t":"Str","c":"next"},{"t":"Space"},{"t":"Str","c":"]"},{"t":"Space"},{"t":"Str","c":"para"}]}]}"#,
            ),
            (
                "a \\foo[x {y ] b\n\nnext ] para\n",
                r#"{"pandoc-api-version":[1,24],"meta":{},"blocks":[{"t":"Para","c":[{"t":"Str","c":"a"},{"t":"Space"},{"t":"RawInline","c":["tex","\\foo[x {y ] "]},{"t":"Str","c":"b"}]},{"t":"Para","c":[{"t":"Str","c":"next"},{"t":"Space"},{"t":"Str","c":"]"},{"t":"Space"},{"t":"Str","c":"para"}]}]}"#,
            ),
            (
                "a \\foo[x % c ]\nb\n\nnext ] para\n",
                r#"{"pandoc-api-version":[1,24],"meta":{},"blocks":[{"t":"Para","c":[{"t":"Str","c":"a"},{"t":"Space"},{"t":"RawInline","c":["tex","\\foo[x % c ]\nb\n\nnext ] "]},{"t":"Str","c":"para"}]}]}"#,
            ),
            (
                "a \\in [0,1) b\n\nnext [l](u) para ] end\n",
                r#"{"pandoc-api-version":[1,24],"meta":{},"blocks":[{"t":"Para","c":[{"t":"Str","c":"a"},{"t":"Space"},{"t":"RawInline","c":["tex","\\in [0,1) b\n\nnext [l]"]},{"t":"Str","c":"(u)"},{"t":"Space"},{"t":"Str","c":"para"},{"t":"Space"},{"t":"Str","c":"]"},{"t":"Space"},{"t":"Str","c":"end"}]}]}"#,
            ),
            (
                "a \\\\\\in [0,1) b\n\nnext ] para\n",
                r#"{"pandoc-api-version":[1,24],"meta":{},"blocks":[{"t":"Para","c":[{"t":"Str","c":"a"},{"t":"Space"},{"t":"Str","c":"\\"},{"t":"RawInline","c":["tex","\\in [0,1) b\n\nnext ] "]},{"t":"Str","c":"para"}]}]}"#,
            ),
            (
                "cost $5 \\foo[x b\n\nnext ] z\n",
                r#"{"pandoc-api-version":[1,24],"meta":{},"blocks":[{"t":"Para","c":[{"t":"Str","c":"cost"},{"t":"Space"},{"t":"Str","c":"$5"},{"t":"Space"},{"t":"RawInline","c":["tex","\\foo[x b\n\nnext ] "]},{"t":"Str","c":"z"}]}]}"#,
            ),
        ] {
            let actual = weavon_ast::json::to_json(&read_with(input, "markdown"));
            assert_eq!(actual, expected, "input: {input:?}");
        }
    }

    /// `expected` is the output of the oracle `pandoc -f markdown -t json`.
    /// The text holds a command and a `[`, but no option of raw TeX starts
    /// there, so the paragraphs stay apart.
    #[test]
    fn a_bracket_that_opens_no_raw_tex_option_keeps_the_paragraphs_apart() {
        for (input, expected) in [
            (
                "a $x \\in [0,1)$ b\n\nnext ] para\n",
                r#"{"pandoc-api-version":[1,24],"meta":{},"blocks":[{"t":"Para","c":[{"t":"Str","c":"a"},{"t":"Space"},{"t":"Math","c":[{"t":"InlineMath"},"x \\in [0,1)"]},{"t":"Space"},{"t":"Str","c":"b"}]},{"t":"Para","c":[{"t":"Str","c":"next"},{"t":"Space"},{"t":"Str","c":"]"},{"t":"Space"},{"t":"Str","c":"para"}]}]}"#,
            ),
            (
                "a $$x \\in [0,1)$$ b\n\nnext ] para\n",
                r#"{"pandoc-api-version":[1,24],"meta":{},"blocks":[{"t":"Para","c":[{"t":"Str","c":"a"},{"t":"Space"},{"t":"Math","c":[{"t":"DisplayMath"},"x \\in [0,1)"]},{"t":"Space"},{"t":"Str","c":"b"}]},{"t":"Para","c":[{"t":"Str","c":"next"},{"t":"Space"},{"t":"Str","c":"]"},{"t":"Space"},{"t":"Str","c":"para"}]}]}"#,
            ),
            (
                "a `\\foo[x` b\n\nnext ] para\n",
                r#"{"pandoc-api-version":[1,24],"meta":{},"blocks":[{"t":"Para","c":[{"t":"Str","c":"a"},{"t":"Space"},{"t":"Code","c":[["",[],[]],"\\foo[x"]},{"t":"Space"},{"t":"Str","c":"b"}]},{"t":"Para","c":[{"t":"Str","c":"next"},{"t":"Space"},{"t":"Str","c":"]"},{"t":"Space"},{"t":"Str","c":"para"}]}]}"#,
            ),
            (
                "a <span title=\"\\foo[x\">s</span> b\n\nnext ] para\n",
                r#"{"pandoc-api-version":[1,24],"meta":{},"blocks":[{"t":"Para","c":[{"t":"Str","c":"a"},{"t":"Space"},{"t":"Span","c":[["",[],[["title","\\foo[x"]]],[{"t":"Str","c":"s"}]]},{"t":"Space"},{"t":"Str","c":"b"}]},{"t":"Para","c":[{"t":"Str","c":"next"},{"t":"Space"},{"t":"Str","c":"]"},{"t":"Space"},{"t":"Str","c":"para"}]}]}"#,
            ),
            (
                "a <!-- \\foo[x --> b\n\nnext ] para\n",
                r#"{"pandoc-api-version":[1,24],"meta":{},"blocks":[{"t":"Para","c":[{"t":"Str","c":"a"},{"t":"Space"},{"t":"RawInline","c":["html","<!-- \\foo[x -->"]},{"t":"Space"},{"t":"Str","c":"b"}]},{"t":"Para","c":[{"t":"Str","c":"next"},{"t":"Space"},{"t":"Str","c":"]"},{"t":"Space"},{"t":"Str","c":"para"}]}]}"#,
            ),
            (
                "a [t](\\foo[x) b\n\nnext ] para\n",
                r#"{"pandoc-api-version":[1,24],"meta":{},"blocks":[{"t":"Para","c":[{"t":"Str","c":"a"},{"t":"Space"},{"t":"Link","c":[["",[],[]],[{"t":"Str","c":"t"}],["\\foo%5Bx",""]]},{"t":"Space"},{"t":"Str","c":"b"}]},{"t":"Para","c":[{"t":"Str","c":"next"},{"t":"Space"},{"t":"Str","c":"]"},{"t":"Space"},{"t":"Str","c":"para"}]}]}"#,
            ),
            (
                "a <http://x.y/\\foo[x> b\n\nnext ] para\n",
                r#"{"pandoc-api-version":[1,24],"meta":{},"blocks":[{"t":"Para","c":[{"t":"Str","c":"a"},{"t":"Space"},{"t":"Link","c":[["",["uri"],[]],[{"t":"Str","c":"http://x.y/\\foo[x"}],["http://x.y/\\foo%5Bx",""]]},{"t":"Space"},{"t":"Str","c":"b"}]},{"t":"Para","c":[{"t":"Str","c":"next"},{"t":"Space"},{"t":"Str","c":"]"},{"t":"Space"},{"t":"Str","c":"para"}]}]}"#,
            ),
            (
                "a^\\foo[x^ b\n\nnext ] para\n",
                r#"{"pandoc-api-version":[1,24],"meta":{},"blocks":[{"t":"Para","c":[{"t":"Str","c":"a"},{"t":"Superscript","c":[{"t":"RawInline","c":["tex","\\foo"]},{"t":"Str","c":"[x"}]},{"t":"Space"},{"t":"Str","c":"b"}]},{"t":"Para","c":[{"t":"Str","c":"next"},{"t":"Space"},{"t":"Str","c":"]"},{"t":"Space"},{"t":"Str","c":"para"}]}]}"#,
            ),
            (
                "a \\textbf[x b\n\nnext ]{q} para\n",
                r#"{"pandoc-api-version":[1,24],"meta":{},"blocks":[{"t":"Para","c":[{"t":"Str","c":"a"},{"t":"Space"},{"t":"RawInline","c":["tex","\\textbf["]},{"t":"Str","c":"x"},{"t":"Space"},{"t":"Str","c":"b"}]},{"t":"Para","c":[{"t":"Str","c":"next"},{"t":"Space"},{"t":"Str","c":"]{q}"},{"t":"Space"},{"t":"Str","c":"para"}]}]}"#,
            ),
            (
                "a \\newcommand[x b\n\nnext ]{q}{r} para\n",
                r#"{"pandoc-api-version":[1,24],"meta":{},"blocks":[{"t":"Para","c":[{"t":"Str","c":"a"},{"t":"Space"},{"t":"Str","c":"\\newcommand[x"},{"t":"Space"},{"t":"Str","c":"b"}]},{"t":"Para","c":[{"t":"Str","c":"next"},{"t":"Space"},{"t":"Str","c":"]{q}{r}"},{"t":"Space"},{"t":"Str","c":"para"}]}]}"#,
            ),
            (
                "a \\textbf[x]{q} para\n",
                r#"{"pandoc-api-version":[1,24],"meta":{},"blocks":[{"t":"Para","c":[{"t":"Str","c":"a"},{"t":"Space"},{"t":"RawInline","c":["tex","\\textbf["]},{"t":"Str","c":"x]{q}"},{"t":"Space"},{"t":"Str","c":"para"}]}]}"#,
            ),
        ] {
            let actual = weavon_ast::json::to_json(&read_with(input, "markdown"));
            assert_eq!(actual, expected, "input: {input:?}");
        }
    }
}
