//! The identifiers of a source text and the places that use them.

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
    /// The byte offset of the identifier, which ends at the end of `full`, or
    /// of the heading.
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
            scan.attributes();
            MARKDOWN
        }
    };
    for rule in rules.lines() {
        let mut parts = rule.split('\t');
        let mut part = || parts.next().unwrap_or_default();
        scan.rule(part(), part(), part().as_bytes());
    }
    for heading in &parsed.outline {
        if !heading.id.is_empty() {
            let line = text.at(heading.start..heading.end).lines().next();
            let end = heading.start + line.unwrap_or_default().len();
            scan.out.push(Mark {
                kind: Kind::Heading,
                file: String::new(),
                name: heading.id.clone(),
                full: heading.start..end,
                start: heading.start,
            });
        }
    }
    scan.out.sort_cold_by_key(|mark| mark.full.start);
    scan.out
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

    /// Adds the identifier of each `{...}` attribute list of Markdown.
    fn attributes(&mut self) {
        let text = self.text;
        for (open, _) in text.match_indices('{') {
            let list = text.at(open + 1..);
            let list = list.at(..list.find(['}', '{', '\n']).unwrap_or(0));
            for (at, _) in list.match_indices('#') {
                if at == 0 || list.at(..at).ends_with(' ') {
                    let name = list.at(at + 1..).split(' ').next().unwrap_or_default();
                    let start = open + at + 2;
                    self.push(Kind::Label, start - 1, start, start + name.len());
                    break;
                }
            }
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
                    // `:ref:` of reStructuredText: `text <label>`.
                    if let Some((_, label)) = target.split_once('<') {
                        target = label.trim_end_matches('>');
                    }
                    let mut at = start + rest.find(target).unwrap_or(0);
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
