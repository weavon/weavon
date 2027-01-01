//! Text helpers: PDF text strings, the joining of text runs into inlines
//! and the inline clean-up.

use weavon_archive::gather::{Gather as _, Put as _, exact, one};
use weavon_ast::slicing::{EditExt as _, SliceExt as _};
use weavon_ast::{Attr, Inline};
use weavon_core::shared::IntoText;
pub(crate) use weavon_core::shared::words_to_inlines as words;
use weavon_cos::BaseEncoding;

use super::content::TextRun;

/// Decodes a PDF text string: UTF-16BE or UTF-8 with a byte order mark,
/// or `PDFDocEncoding`.
pub(crate) fn text_string(bytes: &[u8]) -> String {
    if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        let units = rest
            .chunks(2)
            .map(|pair| u16::from_be_bytes([pair.copy_at(0), *pair.get(1).unwrap_or(&0)]));
        return char::decode_utf16(units)
            .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
            .collect();
    }
    if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return String::from_utf8_lossy(rest).into_owned();
    }
    bytes
        .iter()
        .map(|&byte| {
            BaseEncoding::PdfDoc
                .decode(byte)
                .unwrap_or(char::REPLACEMENT_CHARACTER)
        })
        .collect()
}

/// What goes between two runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Separator {
    None,
    Space,
    /// The first run ends with a hyphen at a line end: remove the hyphen.
    Dehyphen,
}

/// Returns `true` when two runs are on the same line.
pub(crate) fn same_line(first: &TextRun, second: &TextRun) -> bool {
    let size = first.font_size.max(second.font_size).max(0.1);
    (first.y - second.y).abs() <= 0.4 * size
}

/// Returns the separator between two runs in reading order. A horizontal
/// gap above 0.18 of the font size is a space. A line change is a space,
/// or the removal of a hyphen that splits a word.
pub(crate) fn separator(first: &TextRun, second: &TextRun) -> Separator {
    let boundary_space =
        first.text.ends_with(char::is_whitespace) || second.text.starts_with(char::is_whitespace);
    if same_line(first, second) {
        let size = first.font_size.max(second.font_size).max(0.1);
        let gap = second.x - first.end_x;
        let rtl_gap = if second.end_x <= first.x + 0.01 {
            first.x - second.end_x
        } else {
            0.0
        };
        if !boundary_space
            && (gap > 0.18 * size || rtl_gap > 0.18 * size || second.x + size < first.x)
        {
            return Separator::Space;
        }
        return Separator::None;
    }
    if boundary_space {
        return Separator::None;
    }
    let mut tail = first.text.chars().rev();
    match tail.next() {
        Some('\u{00AD}')
            if tail.next().is_some_and(char::is_alphabetic)
                && second.text.chars().next().is_some_and(char::is_lowercase) =>
        {
            return Separator::Dehyphen;
        }
        Some('-' | '\u{2010}')
            if tail.next().is_some_and(char::is_alphabetic)
                && second.text.chars().next().is_some_and(char::is_lowercase) =>
        {
            let prefix_token = first.text.split_whitespace().last().unwrap_or("");
            let stem = prefix_token.strip_suffix(['-', '\u{2010}']).unwrap_or("");
            if weavon_cos::should_preserve_compound_hyphen(stem, &second.text) {
                return Separator::None;
            }
            return Separator::Dehyphen;
        }
        _ => {}
    }
    Separator::Space
}

/// The styles to ignore, for example bold in a heading where each run is
/// bold.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Ignore {
    pub(crate) bold: bool,
    pub(crate) italic: bool,
    pub(crate) monospace: bool,
}

impl Ignore {
    /// Ignores each style that all runs have, so a style of a whole block
    /// does not become inline markup.
    pub(crate) fn uniform(runs: &[&TextRun]) -> Self {
        let nonempty: Vec<&&TextRun> = runs
            .iter()
            .filter(|run| !run.text.trim().is_empty())
            .gather();
        if nonempty.is_empty() {
            return Ignore::default();
        }
        Ignore {
            bold: nonempty.iter().all(|run| run.bold),
            italic: nonempty.iter().all(|run| run.italic),
            monospace: false,
        }
    }
}

pub(crate) use weavon_pages::layout::Script;

pub(crate) fn script(run: &TextRun, size: f64, baseline: f64) -> Script {
    Script::from_rise(run.font_size as f32, size as f32, (run.y - baseline) as f32)
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Style {
    bold: bool,
    italic: bool,
    monospace: bool,
    script: Script,
}

fn same_script_line(a: &TextRun, b: &TextRun) -> bool {
    let size = a.font_size.max(b.font_size).max(0.1);
    let dy = (a.y - b.y).abs();
    dy <= 0.4 * size || (a.font_size.min(b.font_size) <= 0.85 * size && dy <= 0.9 * size)
}

/// Joins runs in reading order into inlines. Bold runs become `Strong`,
/// italic runs `Emph` and monospace runs `Code`.
pub(crate) fn assemble(runs: &[&TextRun], ignore: Ignore) -> Vec<Inline> {
    let mut tagged = Vec::with_capacity(runs.len());
    for line in runs.chunk_by(|a, b| {
        same_script_line(a, b) && (a.end_x - b.x).abs() <= 0.5 * a.font_size.max(b.font_size)
    }) {
        let mut anchor = line[0];
        for &run in line {
            if run.font_size > anchor.font_size {
                anchor = run;
            }
        }
        for &run in line {
            tagged.push((run, script(run, anchor.font_size, anchor.y)));
        }
    }
    assemble_with_scripts(&tagged, ignore)
}

pub(crate) fn assemble_with_scripts(runs: &[(&TextRun, Script)], ignore: Ignore) -> Vec<Inline> {
    let mut segments: Vec<(Style, String)> = Vec::new();
    let mut previous: Option<(&TextRun, Script)> = None;
    for &(run, script) in runs {
        let style = Style {
            bold: run.bold && !ignore.bold,
            italic: run.italic && !ignore.italic,
            monospace: run.monospace && !ignore.monospace,
            script,
        };
        if let Some((prev_run, prev_script)) = previous
            && let Some((_, text)) = segments.last_mut()
        {
            let sep = script_separator(prev_run, prev_script, run, script);
            match sep {
                Separator::Space => {
                    if prev_script != Script::Normal && script == Script::Normal {
                        segments.push((
                            Style {
                                bold: false,
                                italic: false,
                                monospace: false,
                                script: Script::Normal,
                            },
                            " ".to_owned(),
                        ));
                    } else {
                        text.push(' ');
                    }
                }
                Separator::Dehyphen => {
                    text.pop();
                }
                Separator::None => {}
            }
        }
        match segments.last_mut() {
            Some((last, text))
                if *last == style || (script != Script::Normal && last.script == script) =>
            {
                last.bold &= style.bold;
                last.italic &= style.italic;
                last.monospace &= style.monospace;
                text.push_str(&run.text);
            }
            _ => segments.push((style, run.text.clone())),
        }
        previous = Some((run, script));
    }
    let mut out = Vec::new();
    for (style, text) in segments {
        styled(&mut out, style, &text);
    }
    clean(out)
}

fn script_separator(
    first: &TextRun,
    first_script: Script,
    second: &TextRun,
    second_script: Script,
) -> Separator {
    if first_script != second_script {
        let size = first.font_size.max(second.font_size).max(0.1);
        if (first.y - second.y).abs() <= 0.9 * size {
            let boundary_space = first.text.ends_with(char::is_whitespace)
                || second.text.starts_with(char::is_whitespace);
            if boundary_space {
                return Separator::None;
            }
            let gap = second.x - first.end_x;
            if second_script != Script::Normal {
                return if gap > 0.35 * size || second.x + size < first.x {
                    Separator::Space
                } else {
                    Separator::None
                };
            }
            return if gap > 0.18 * size || second.x + size < first.x {
                Separator::Space
            } else {
                Separator::None
            };
        }
    }
    separator(first, second)
}

/// Adds styled text. Spaces at the ends stay outside the markup.
fn styled(out: &mut Vec<Inline>, style: Style, text: &str) {
    let core = text.trim();
    if core.is_empty() {
        if !text.is_empty() {
            out.push(Inline::Space);
        }
        return;
    }
    if text.starts_with(char::is_whitespace) {
        out.push(Inline::Space);
    }
    let mut inner = if style.monospace {
        one(Inline::code(Attr::default(), core.into_text()))
    } else {
        words(core)
    };
    if !style.monospace && style.italic {
        inner = one(Inline::Emph(inner));
    }
    if !style.monospace && style.bold {
        inner = one(Inline::Strong(inner));
    }
    match style.script {
        Script::Super => out.put(Inline::Superscript(inner)),
        Script::Sub => out.put(Inline::Subscript(inner)),
        Script::Normal => out.extend(inner),
    }
    if text.ends_with(char::is_whitespace) {
        out.push(Inline::Space);
    }
}

/// Joins adjacent `Str` inlines, removes repeated spaces and removes
/// spaces at the ends.
pub(crate) fn clean(inlines: Vec<Inline>) -> Vec<Inline> {
    let mut out: Vec<Inline> = Vec::with_capacity(inlines.len());
    for inline in inlines {
        match inline {
            Inline::Space => {
                if !matches!(out.last(), None | Some(Inline::Space)) {
                    out.push(Inline::Space);
                }
            }
            Inline::Str(text) if text.is_empty() => {}
            Inline::Str(text) => match out.last_mut() {
                Some(Inline::Str(last)) => last.push_str(&text),
                _ => out.push(Inline::Str(text)),
            },
            other => out.push(other),
        }
    }
    while matches!(out.last(), Some(Inline::Space)) {
        out.pop();
    }
    if matches!(out.first(), Some(Inline::Space)) {
        out.remove_at(0);
    }
    exact(out)
}

/// Returns the plain text of inlines.
pub(crate) fn plain(inlines: &[Inline]) -> String {
    let mut out = String::new();
    for inline in inlines {
        match inline {
            Inline::Str(text) => out.push_str(text),
            Inline::Code(b) => out.push_str(&b.1),
            Inline::Space | Inline::SoftBreak | Inline::LineBreak => out.push(' '),
            Inline::Emph(inner)
            | Inline::Strong(inner)
            | Inline::Underline(inner)
            | Inline::Strikeout(inner)
            | Inline::Superscript(inner)
            | Inline::Subscript(inner)
            | Inline::SmallCaps(inner)
            | Inline::Quoted(_, inner) => out.push_str(&plain(inner)),
            Inline::Span(b) => out.push_str(&plain(&b.1)),
            Inline::Link(b) => out.push_str(&plain(&b.1)),
            _ => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(text: &str, x: f64, y: f64, end_x: f64, bold: bool) -> TextRun {
        TextRun {
            text: text.into(),
            x,
            y,
            end_x,
            font_size: 10.0,
            bold,
            italic: false,
            monospace: false,
            mcid: None,
            is_artifact: false,
            rtl_ordered: false,
            vertical: false,
        }
    }

    #[test]
    fn joins_runs_with_spaces_styles_and_hyphens() {
        let first = run("Hello", 0.0, 100.0, 25.0, false);
        let second = run("bold", 28.0, 100.0, 45.0, true);
        let third = run("inter-", 50.0, 100.0, 80.0, false);
        let fourth = run("national", 0.0, 88.0, 40.0, false);
        let inlines = assemble(&[&first, &second, &third, &fourth], Ignore::default());
        assert_eq!(
            inlines,
            vec![
                Inline::Str("Hello".into()),
                Inline::Space,
                Inline::Strong(vec![Inline::Str("bold".into())]),
                Inline::Space,
                Inline::Str("international".into()),
            ]
        );
    }

    #[test]
    fn decodes_text_strings() {
        assert_eq!(text_string(b"\xFE\xFF\x00A\x03\xB1"), "Aα");
        assert_eq!(text_string(b"\xEF\xBB\xBFcaf\xC3\xA9"), "café");
        assert_eq!(text_string(b"\x93fi\x94"), "\u{FB01}fi\u{FB02}");
    }

    #[test]
    fn preserves_unicode_u2010_internal_hyphens_across_line_breaks() {
        for (first_text, second_text, expected) in [
            (
                "mother\u{2010}in\u{2010}",
                "law",
                "mother\u{2010}in\u{2010}law",
            ),
            (
                "state\u{2010}of\u{2010}",
                "the\u{2010}art",
                "state\u{2010}of\u{2010}the\u{2010}art",
            ),
            ("end\u{2010}to\u{2010}", "end", "end\u{2010}to\u{2010}end"),
            ("doc\u{2010}", "ument", "document"),
        ] {
            let first = run(first_text, 0.0, 100.0, 60.0, false);
            let second = run(second_text, 0.0, 86.0, 40.0, false);
            let inlines = assemble(&[&first, &second], Ignore::default());
            assert_eq!(plain(&inlines), expected, "{first_text} + {second_text}");
        }
    }

    #[test]
    fn preserves_numeric_prefix_compound_hyphens_across_line_breaks() {
        for (first_text, second_text, expected) in [
            ("10-year-", "old", "10-year-old"),
            ("5-a-", "side", "5-a-side"),
            ("(10-year-", "old)", "(10-year-old)"),
            ("10\u{2010}year\u{2010}", "old", "10\u{2010}year\u{2010}old"),
            ("-doc-", "ument", "-document"),
            ("doc-", "ument", "document"),
        ] {
            let first = run(first_text, 0.0, 100.0, 60.0, false);
            let second = run(second_text, 0.0, 86.0, 40.0, false);
            let inlines = assemble(&[&first, &second], Ignore::default());
            assert_eq!(plain(&inlines), expected, "{first_text} + {second_text}");
        }
    }
}
