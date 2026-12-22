//! The identifiers of a source text and the places that use them.

use std::collections::BTreeSet;
use std::ops::Range;
use weavon_ast::SortCold as _;
use weavon_ast::slicing::SliceExt as _;

use weavon::FormatId;
use weavon::ast::source::NodeKind;
use weavon_core::shared::percent_decode;

use super::document::{Parsed, key_char};
use super::references::bib_entries;

/// What a [`Mark`] is. The definitions come before the uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Kind {
    /// A heading with the identifier that the reader gives it.
    Heading,
    /// An identifier in the source, for example `{#sec:one}`.
    Label,
    /// The key of a bibliography entry.
    Entry,
    /// The identifier before the text of a footnote.
    Note,
    /// A citation or a cross-reference, for example `@sec:one`.
    Use,
    /// A reference to a footnote.
    NoteUse,
    /// The target of a link: a file, an identifier, or both.
    Link,
}

impl Kind {
    pub(super) fn defines(self) -> bool {
        self <= Kind::Note
    }
}

/// One identifier in a source text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Mark {
    pub(super) kind: Kind,
    /// The path before the `#` of a link target.
    pub(super) file: String,
    /// The identifier. A link to a file without an identifier has none.
    pub(super) name: String,
    /// The byte range of the full mark, for example `@key` or `a.md#id`.
    pub(super) full: Range<usize>,
    /// The byte offset of the identifier, which ends at the end of `full`. For
    /// a heading, the offset where [`with_id`] changes the line.
    pub(super) start: usize,
}

/// The text before an identifier, the characters that end the identifier,
/// and the kind of the rule, for each format. A tab separates the parts. The
/// kinds are `D` for a label, `U` for a use, `C` for a citation command, `L`
/// for a link, and `N` for a footnote.
const MARKDOWN: &str = "](\t) \tL\n]: \t \tL\nhref=\"\t\"\tL\nid=\"\t\"\tD\n[^\t] \tN\n@\t\tU";
const LATEX: &str = "\\label{\t}\tD\nref{\t}\tU\n\\hyperref[\t]\tU\ncite\t}\tC";
const ORG: &str =
    ":CUSTOM_ID: \t \tD\n#+NAME: \t \tD\n#+name: \t \tD\n[[\t]\tL\n[fn:\t]:\tN\n@\t\tU";
const RST: &str = ".. _\t:\tD\n:ref:`\t`\tU\n[#\t]\tN";
const ASCIIDOC: &str = "[[\t],\tD\n[#\t],.\tD\n<<\t>,\tL\nxref:\t[\tL\nlink:\t[\tL";
const TYPST: &str = "<\t>\tD\n@\t\tU";
const HTML: &str = "id=\"\t\"\tD\nhref=\"\t\"\tL";

/// The largest number of bytes that a rule reads to find the start or the end
/// of a mark.
const MAX_MARK: usize = 1 << 10;

/// Returns the marks of a text in text order.
pub(super) fn marks(text: &str, format: Option<FormatId>, parsed: &Parsed) -> Vec<Mark> {
    let mut scan = Scan {
        text,
        code: code(text, format, parsed),
        out: Vec::new(),
    };
    let mut lists = Vec::new();
    let rules = match format {
        Some(FormatId::Bibtex | FormatId::Biblatex) => {
            for entry in bib_entries(text) {
                let end = entry.start + entry.key.len();
                scan.push(Kind::Entry, entry.start, entry.start, end);
            }
            return scan.out;
        }
        Some(FormatId::Latex) => LATEX,
        Some(FormatId::Org) => ORG,
        Some(FormatId::Rst) => RST,
        Some(FormatId::Asciidoc) => ASCIIDOC,
        Some(FormatId::Typst) => TYPST,
        Some(FormatId::Html) => HTML,
        _ => {
            lists = attribute_lists(text, format == Some(FormatId::CommonmarkX));
            for id in lists.iter().filter_map(|list| list.id.clone()) {
                scan.push(Kind::Label, id.start - 1, id.start, id.end);
            }
            MARKDOWN
        }
    };
    for rule in rules.lines() {
        let mut parts = rule.split('\t');
        let mut part = || parts.next().unwrap_or_default();
        scan.rule(part(), part(), part().as_bytes());
    }
    // An attribute list after one of these inlines is not a list of the heading.
    let inlines = parsed.nodes.iter().filter(|(kind, _)| {
        matches!(
            kind,
            NodeKind::Code
                | NodeKind::Image
                | NodeKind::Link
                | NodeKind::RawInline
                | NodeKind::SmallCaps
                | NodeKind::Span
                | NodeKind::Underline
        )
    });
    let mut inlines: Vec<usize> = inlines.map(|(_, range)| range.end).collect();
    inlines.sort_unstable();
    for heading in &parsed.outline {
        if !heading.id.is_empty() {
            let line = text.at(heading.start..heading.end).lines().next();
            let line = line.unwrap_or_default();
            let end = heading.start + line.len();
            let last = heading.start + line.trim_end().len();
            let list = lists.binary_search_by_key(&last, |list| list.end).ok();
            let list = list.filter(|_| inlines.binary_search(&last).is_err());
            let place = list.map(|index| {
                let list = lists.at(index);
                list.id.as_ref().map_or(list.start, |id| id.start)
            });
            scan.out.push(Mark {
                kind: Kind::Heading,
                file: String::new(),
                name: heading.id.clone(),
                full: heading.start..end,
                start: place.unwrap_or(end),
            });
        }
    }
    scan.out.sort_cold_by_key(|mark| mark.full.start);
    scan.out
}

struct AttributeList {
    /// The byte offset after the opening brace.
    start: usize,
    /// The byte range of the identifier that the format keeps.
    id: Option<Range<usize>>,
    /// The byte offset after the closing brace.
    end: usize,
}

/// Returns the attribute lists of a text in text order. A list has no blank
/// line. `first_id` tells if the first identifier of a list applies, and not
/// the last one.
fn attribute_lists(text: &str, first_id: bool) -> Vec<AttributeList> {
    let mut lists = Vec::new();
    let mut visited = BTreeSet::new();
    let (mut at, mut end) = (0, 0);
    for line in text.split_inclusive('\n') {
        end += line.len();
        if end < text.len() && !line.trim_start_matches(is_margin).is_empty() {
            continue;
        }
        let block = text.at(..end);
        while let Some(open) = block.at(at..).find('{') {
            let before = block.at(..at + open);
            let escapes = before.len() - before.trim_end_matches('\\').len();
            at += open + 1;
            if escapes % 2 == 0
                && let Some(list) = attribute_list(block, at, first_id, &mut visited)
            {
                at = list.end;
                lists.push(list);
            }
        }
        at = end;
    }
    lists
}

/// Tells if a character can come before the text of a line in a block quote.
fn is_margin(c: char) -> bool {
    c == '>' || c.is_whitespace()
}

/// Reads the attribute list whose text starts at `start`. An attribute in
/// `visited` is part of a text that is not a list, thus no list has it.
fn attribute_list(
    text: &str,
    start: usize,
    first_id: bool,
    visited: &mut BTreeSet<usize>,
) -> Option<AttributeList> {
    let (mut at, mut id) = (start, None);
    loop {
        let rest = text.at(at..);
        let mut item = rest.trim_start();
        let space = rest.at(..rest.len() - item.len());
        if space.contains('\n') {
            item = item.trim_start_matches(is_margin);
        }
        let from = text.len() - item.len();
        if item.starts_with('}') {
            let end = from + 1;
            return Some(AttributeList { start, id, end });
        }
        if at > start && space.is_empty() || !visited.insert(from) {
            return None;
        }
        at = from + attribute_len(item)?;
        if item.starts_with('#') && !(first_id && id.is_some()) {
            id = Some(from + 1..at);
        }
    }
}

/// Returns the number of bytes of the attribute at the start of a text.
fn attribute_len(text: &str) -> Option<usize> {
    let first = text.chars().next()?;
    let tail = text.at(first.len_utf8()..);
    let name = tail.find(|c: char| !c.is_alphanumeric() && !"-_:.".contains(c));
    let name = name.unwrap_or(tail.len());
    match first {
        '#' | '.' if name > 0 => return Some(1 + name),
        '-' if name == 0 => return Some(1),
        _ if first == '_' || first.is_alphabetic() => {}
        _ => return None,
    }
    let value = tail.at(name..).strip_prefix('=')?;
    let Some(quote) = value.chars().next().filter(|c| matches!(c, '"' | '\'')) else {
        let end = |c: char| c.is_whitespace() || matches!(c, '{' | '}');
        return Some(text.len() - value.len() + value.find(end).unwrap_or(value.len()));
    };
    let value = value.at(1..);
    let mut escaped = false;
    let end = value.find(|c| {
        let end = c == quote && !escaped;
        escaped = c == '\\' && !escaped;
        end
    })?;
    Some(text.len() - value.len() + end + 1)
}

/// Returns the byte range and the new text of the edit that gives a heading
/// an identifier.
pub(super) fn with_id(text: &str, heading: &Mark, id: &str) -> (Range<usize>, String) {
    let start = heading.start;
    if start == heading.full.end {
        return (start..start, weavon_data::concat3(" {#", id, "}"));
    }
    let ends = |c: char| c.is_whitespace() || c == '}';
    let rest = text.at(start..);
    if text.at(..start).ends_with('#') {
        let len = rest.find(ends).unwrap_or(rest.len());
        return (start..start + len, id.to_owned());
    }
    let space = if rest.starts_with(ends) { "" } else { " " };
    (start..start, weavon_data::concat3("#", id, space))
}

/// Returns the byte ranges of code, math and comments. Their text holds no
/// mark. The attributes of a code block and of inline code stay out. For
/// a reader without source spans, the result has only the fenced code blocks.
fn code(text: &str, format: Option<FormatId>, parsed: &Parsed) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    for (kind, range) in &parsed.nodes {
        let node = text.get(range.clone()).unwrap_or_default();
        match kind {
            NodeKind::CodeBlock => {
                let first = node.find('\n').unwrap_or(node.len());
                out.push(range.start + first..range.end);
            }
            NodeKind::Code => {
                let last = node.rfind('`').unwrap_or(node.len());
                out.push(range.start..range.start + last);
            }
            NodeKind::Math => out.push(range.clone()),
            NodeKind::RawInline | NodeKind::RawBlock if node.starts_with("<!--") => {
                out.push(range.clone());
            }
            _ => {}
        }
    }
    // The text of a footnote can come long after its place in the tree.
    out.sort_cold_by_key(|range| range.start);
    let (open, close) = match format {
        Some(FormatId::Org) => ("#+begin_src", "#+end_src"),
        Some(FormatId::Asciidoc) => ("----", "----"),
        Some(FormatId::Djot) => ("```", "```"),
        _ => return out,
    };
    let (mut block, mut offset) = (None, 0);
    for line in text.split_inclusive('\n') {
        let fence = if block.is_none() { open } else { close };
        let start = line.trim_start().get(..fence.len());
        if start.is_some_and(|start| start.eq_ignore_ascii_case(fence)) {
            match block.take() {
                Some(from) => out.push(from..offset),
                None => block = Some(offset),
            }
        }
        offset += line.len();
    }
    out
}

/// Returns the byte offset of the first `close` character, line end or text
/// end. The result is `None` when the first [`MAX_MARK`] bytes have none.
fn end_of(text: &str, close: &str) -> Option<usize> {
    let mut bytes = text.bytes().take(MAX_MARK);
    bytes
        .position(|byte| byte == b'\n' || close.as_bytes().contains(&byte))
        .or_else(|| (text.len() < MAX_MARK).then_some(text.len()))
}

struct Scan<'t> {
    text: &'t str,
    code: Vec<Range<usize>>,
    out: Vec<Mark>,
}

impl Scan<'_> {
    fn push(&mut self, kind: Kind, full: usize, start: usize, end: usize) {
        let after = self.code.partition_point(|range| range.start <= start);
        let hidden = after > 0 && self.code.at(after - 1).end > start;
        if start < end && !hidden {
            self.out.push(Mark {
                kind,
                file: String::new(),
                name: self.text.at(start..end).to_owned(),
                full: full..end,
                start,
            });
        }
    }

    /// Adds the mark after each `open` that ends before a character of
    /// `close`.
    fn rule(&mut self, open: &str, close: &str, kind: &[u8]) {
        let text = self.text;
        for (at, _) in text.match_indices(open) {
            let mut start = at + open.len();
            let before = text.at(..at);
            let rest = text.at(start..);
            if kind == b"U" && close.is_empty() {
                if !before.ends_with(|c| c == '\\' || c != '-' && key_char(c)) {
                    let len = rest.find(|c| !key_char(c)).unwrap_or(rest.len());
                    let name = rest
                        .at(..len)
                        .trim_end_matches(['.', ':', ',', '-', '/', '#']);
                    self.push(Kind::Use, at, start, start + name.len());
                }
                continue;
            }
            if kind == b"C" {
                // `\parencites[see][p. 3]{one,two}`: the keys are in the braces.
                if !before.trim_end_matches(char::is_alphabetic).ends_with('\\') {
                    continue;
                }
                let Some(brace) = end_of(rest, "{") else {
                    continue;
                };
                let command = rest.at(..brace);
                let options = command.trim_start_matches(|c: char| c.is_alphabetic() || c == '*');
                if !options.is_empty() && !options.starts_with('[') {
                    continue;
                }
                start += (brace + 1).min(rest.len());
            }
            let rest = text.at(start..);
            let Some(end) = end_of(rest, close) else {
                continue;
            };
            let mut target = rest.at(..end);
            let after = rest.at(end..);
            match kind {
                b"L" => {
                    if open == "]: " {
                        let mut line = before.bytes().rev().take(MAX_MARK);
                        let line = line.position(|byte| byte == b'\n').unwrap_or(at);
                        let label = before.at(at - line..).trim_start();
                        if !label.starts_with('[') || label.starts_with("[^") {
                            continue;
                        }
                    }
                    if let Some(angle) = target.strip_prefix('<') {
                        start += 1;
                        target = angle.trim_end_matches('>');
                    }
                    let bare = !target.contains(['#', '.', '/']);
                    if bare && matches!(open, "<<" | "xref:") {
                        self.push(Kind::Use, start, start, start + target.len());
                    } else if !bare || open != "[[" {
                        self.link(start, target);
                    }
                }
                b"N" => {
                    let Some(after) = after.strip_prefix(']') else {
                        continue;
                    };
                    let own_line = before.is_empty() || before.ends_with('\n');
                    let text_start = if open == "[^" { ':' } else { ' ' };
                    let note = own_line && after.starts_with(text_start) || before.ends_with(".. ");
                    let kind = if note { Kind::Note } else { Kind::NoteUse };
                    self.push(kind, start, start, start + target.len());
                }
                b"D" => self.push(Kind::Label, start, start, start + target.len()),
                _ if before.ends_with("\\h") => {}
                _ => {
                    let mut at = start;
                    // `:ref:` of reStructuredText: `text <label>`.
                    if open == ":ref:`"
                        && let Some(link) = target.strip_suffix('>')
                        && let Some((_, label)) = link.rsplit_once('<')
                    {
                        target = label;
                        at += link.len() - label.len();
                    }
                    for name in target.split(',') {
                        let key = name.trim();
                        let from = at + name.len() - name.trim_start().len();
                        self.push(Kind::Use, from, from, from + key.len());
                        at += name.len() + 1;
                    }
                }
            }
        }
    }

    /// Adds a link target that is not a URL.
    fn link(&mut self, full: usize, target: &str) {
        let local = target.strip_prefix("file:").unwrap_or(target);
        let (file, name) = local.split_once('#').unwrap_or((local, ""));
        let file = file.trim_end_matches("::");
        if file.contains(':') || file.starts_with("//") {
            return;
        }
        let end = full + target.len();
        let before = self.out.len();
        self.push(Kind::Link, full, full, end);
        if self.out.len() > before
            && let Some(mark) = self.out.last_mut()
        {
            mark.file = percent_decode(file.split('?').next().unwrap_or_default());
            mark.name = percent_decode(name);
            mark.start = end - name.len();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attribute_lists_follow_the_pandoc_syntax() {
        let cases: [(&str, &[(&str, &str)]); 13] = [
            ("# A \\{#a}", &[]),
            ("# A {#a,.b}", &[]),
            ("# A {#a/b}", &[]),
            ("# A {#a", &[]),
            ("# A {#a} {.b #c}", &[("{#a}", "a"), ("{.b #c}", "c")]),
            ("{k=\"{#b}\" #a}", &[("{k=\"{#b}\" #a}", "a")]),
            ("{k=\"a\\\"} b\" #c}", &[("{k=\"a\\\"} b\" #c}", "c")]),
            ("{#new{.a}", &[("{.a}", "")]),
            ("{#a k=\"b\nc\"}", &[("{#a k=\"b\nc\"}", "a")]),
            ("{#a k=\"b\n\nc\" }", &[]),
            ("> {#a\n>\n> .b}", &[]),
            ("{k=\"a {#b}", &[("{#b}", "b")]),
            ("{k='{#a .b", &[]),
        ];
        for (text, expected) in cases {
            let lists = attribute_lists(text, false);
            let lists = lists.into_iter().map(|list| {
                let id = list.id.unwrap_or_default();
                (text.at(list.start - 1..list.end), text.at(id))
            });
            assert_eq!(lists.collect::<Vec<_>>(), expected, "{text}");
        }
    }
}
