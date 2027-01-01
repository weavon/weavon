//! The identifiers of a source text and the places that use them.

use std::ops::Range;
use weavon_ast::slicing::SliceExt as _;
use weavon_ast::{SortCold as _, SortColdFn as _};

use weavon::FormatId;
use weavon::ast::source::NodeKind;
use weavon_core::shared::percent_decode;

use super::attributes::attribute_lists;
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
    /// The byte range of the identifier. For a heading with no identifier in
    /// an attribute list, the empty range where [`with_id`] adds one.
    pub(super) id: Range<usize>,
}

/// The text before an identifier, the characters that end the identifier,
/// and the kind of the rule, for each format. A tab separates the parts. The
/// kinds are `D` for a label, `U` for a use, `C` for a citation command, `L`
/// for a link, and `N` for a footnote.
fn rules_for(index: usize) -> &'static str {
    cold!(
        "](\t) \tL\n]: \t \tL\nhref=\"\t\"\tL\nid=\"\t\"\tD\n[^\t] \tN\n@\t\tU\x0b\\label{\t}\tD\nref{\t}\tU\n\\hyperref[\t]\tU\ncite\t}\tC\x0b:CUSTOM_ID: \t \tD\n#+NAME: \t \tD\n#+name: \t \tD\n[[\t]\tL\n[fn:\t]:\tN\n@\t\tU\x0b.. _\t:\tD\n:ref:`\t`\tU\n[#\t]\tN\x0b[[\t],\tD\n[#\t],.\tD\n<<\t>,\tL\nxref:\t[\tL\nlink:\t[\tL\x0b<\t>\tD\n@\t\tU\x0bid=\"\t\"\tD\nhref=\"\t\"\tL"
    )
    .split('\x0b')
    .nth(index)
    .unwrap_or_default()
}

/// The largest number of bytes that a rule reads to find the start or the end
/// of a mark.
const MAX_MARK: usize = 1 << 10;

/// Returns the marks of a text in text order.
pub(super) fn marks(text: &str, format: Option<FormatId>, parsed: &Parsed) -> Vec<Mark> {
    let mut scan = Scan {
        text,
        hidden: code(text, format, parsed),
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
        Some(FormatId::Latex) => rules_for(1),
        Some(FormatId::Org) => rules_for(2),
        Some(FormatId::Rst) => rules_for(3),
        Some(FormatId::Asciidoc) => rules_for(4),
        Some(FormatId::Typst) => rules_for(5),
        Some(FormatId::Html) => rules_for(6),
        _ => {
            let raw = parsed
                .nodes
                .iter()
                .filter(|(kind, _)| matches!(kind, NodeKind::RawInline | NodeKind::RawBlock));
            let mut opaque = scan.hidden.clone();
            opaque.extend(raw.map(|(_, range)| range.clone()));
            opaque.sort_cold_fn(|a, b| a.start.cmp(&b.start));
            lists = attribute_lists(text, format, &opaque);
            for id in lists.iter().filter_map(|list| list.id.clone()) {
                let sign = usize::from(text.at(..id.start).ends_with('#'));
                scan.push(Kind::Label, id.start - sign, id.start, id.end);
            }
            let full = lists.iter().map(|list| list.full.clone());
            scan.hidden.extend(full);
            scan.hidden.sort_cold_fn(|a, b| a.start.cmp(&b.start));
            rules_for(0)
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
    inlines.sort_cold();
    for heading in &parsed.outline {
        if !heading.id.is_empty() {
            let line = text.at(heading.start..heading.end).lines().next();
            let line = line.unwrap_or_default();
            let end = heading.start + line.len();
            let last = heading.start + line.trim_end().len();
            let list = lists.binary_search_by_key(&last, |list| list.full.end).ok();
            let list = list.filter(|_| inlines.binary_search(&last).is_err());
            let id = list.map(|index| {
                let list = lists.at(index);
                let start = list.full.start + 1;
                list.id.clone().unwrap_or(start..start)
            });
            scan.out.push(Mark {
                kind: Kind::Heading,
                file: String::new(),
                name: heading.id.clone(),
                full: heading.start..end,
                id: id.unwrap_or(end..end),
            });
        }
    }
    scan.out
        .sort_cold_fn(|a, b| a.full.start.cmp(&b.full.start));
    scan.out
}

/// Returns the byte range and the new text of the edit that gives a heading
/// an identifier.
pub(super) fn with_id(text: &str, heading: &Mark, id: &str) -> (Range<usize>, String) {
    let place = heading.id.clone();
    let new = if place.start == heading.full.end {
        weavon_data::concat3(" {#", id, "}")
    } else if text.at(..place.start).ends_with('{') {
        let rest = text.at(place.end..);
        let space = if rest.starts_with(|c: char| c.is_whitespace() || c == '}') {
            ""
        } else {
            " "
        };
        weavon_data::concat3("#", id, space)
    } else {
        id.to_owned()
    };
    (place, new)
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
                // An indented code block has no line for its markup.
                let markup = ["```", "~~~", "<", "\\"]
                    .iter()
                    .any(|start| node.starts_with(start));
                let line = node.find('\n').unwrap_or(node.len());
                let first = if markup { line } else { 0 };
                out.push(range.start + first..range.end);
            }
            NodeKind::Code => {
                out.push(range.start..range.start + code_len(node));
            }
            NodeKind::Math => out.push(range.clone()),
            NodeKind::RawInline | NodeKind::RawBlock if node.starts_with("<!--") => {
                out.push(range.clone());
            }
            _ => {}
        }
    }
    // The text of a footnote can come long after its place in the tree.
    out.sort_cold_fn(|a, b| a.start.cmp(&b.start));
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

/// Returns the length of inline code without its attributes.
fn code_len(node: &str) -> usize {
    let ticks = |text: &str| text.len() - text.trim_start_matches('`').len();
    let open = ticks(node);
    let mut at = open;
    while let Some(next) = node.at(at..).find('`') {
        let run = ticks(node.at(at + next..));
        at += next + run;
        if run == open {
            return at;
        }
    }
    node.len()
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
    /// The sorted byte ranges that hold no mark.
    hidden: Vec<Range<usize>>,
    out: Vec<Mark>,
}

impl Scan<'_> {
    fn push(&mut self, kind: Kind, full: usize, start: usize, end: usize) {
        let after = self.hidden.partition_point(|range| range.start <= start);
        let hidden = after > 0 && self.hidden.at(after - 1).end > start;
        if start < end && !hidden {
            self.out.push(Mark {
                kind,
                file: String::new(),
                name: self.text.at(start..end).to_owned(),
                full: full..end,
                id: start..end,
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
            mark.id.start = end - name.len();
        }
    }
}
