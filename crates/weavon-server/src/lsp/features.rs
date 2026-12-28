//! Folding ranges, semantic tokens and inlay hints of an open document.

use std::ops::Range;
use weavon_ast::slicing::SliceExt as _;

use weavon::CancelToken;
use weavon::ast::source::NodeKind;

use super::document::{Doc, Lines};
use super::references::section_end;
use super::scan::Kind;
use super::{Lsp, json_str};

/// The token types of the legend, in the order of the token numbers.
pub(super) fn token_types() -> &'static str {
    cold!(r#"["heading","emphasis","strong","code","link","citation","math","footnote"]"#)
}
const HEADING: u8 = 1;
const EMPHASIS: u8 = 2;
const STRONG: u8 = 3;
const CODE: u8 = 4;
const LINK: u8 = 5;
const CITATION: u8 = 6;
const MATH: u8 = 7;
const FOOTNOTE: u8 = 8;

/// The largest number of characters of an inlay hint.
const MAX_HINT: usize = 40;

/// Returns the byte range of the YAML front matter with its two fences.
fn front_matter(text: &str) -> Option<Range<usize>> {
    let start = text.len() - text.trim_start_matches('\u{feff}').len();
    let mut end = start;
    for (index, line) in text.at(start..).split_inclusive('\n').enumerate() {
        end += line.len();
        match line.trim_end() {
            "---" if index == 0 => {}
            _ if index == 0 => return None,
            "---" | "..." => return Some(start..end),
            _ => {}
        }
    }
    None
}

/// Returns the folding ranges that have more than one line.
#[inline(never)]
pub(super) fn folding(doc: &Doc, lines: &Lines<'_>) -> Vec<String> {
    let text = doc.text.as_str();
    let mut ranges: Vec<Range<usize>> = front_matter(text).into_iter().collect();
    let heads = &doc.parsed.outline;
    for (index, head) in heads.iter().enumerate() {
        ranges.push(head.start..section_end(heads, index, text.len()));
    }
    for (kind, range) in &doc.parsed.nodes {
        if matches!(
            kind,
            NodeKind::CodeBlock
                | NodeKind::Div
                | NodeKind::BulletList
                | NodeKind::OrderedList
                | NodeKind::DefinitionList
                | NodeKind::BlockQuote
                | NodeKind::Table
        ) {
            ranges.push(range.clone());
        }
    }
    let mut out = Vec::new();
    for range in ranges {
        let body = text.get(range.clone()).unwrap_or_default().trim_end();
        let (first, _) = lines.position(range.start);
        let (last, _) = lines.position(range.start + body.len());
        if last > first {
            out.push(weavon_ast::join_text!(
                r#"{"startLine":"#,
                first,
                r#","endLine":"#,
                last,
                "}"
            ));
        }
    }
    out
}

/// Returns the `data` of `textDocument/semanticTokens/full`. A token has one
/// type and stays in one line, so the inner node of two nodes gets its text.
#[inline(never)]
pub(super) fn semantic_tokens(doc: &Doc, lines: &Lines<'_>) -> String {
    let text = doc.text.as_str();
    let mut types = vec![0u8; text.len()];
    let mut paint = |range: Range<usize>, kind: u8| {
        if let Some(part) = types.get_mut(range) {
            part.fill(kind);
        }
    };
    for head in &doc.parsed.outline {
        paint(head.start..head.end, HEADING);
    }
    for (kind, range) in &doc.parsed.nodes {
        let kind = match kind {
            NodeKind::Emph => EMPHASIS,
            NodeKind::Strong => STRONG,
            NodeKind::Code => CODE,
            NodeKind::Link | NodeKind::Image => LINK,
            NodeKind::Math => MATH,
            _ => continue,
        };
        paint(range.clone(), kind);
    }
    for mark in &doc.marks {
        let kind = match mark.kind {
            Kind::Use => CITATION,
            Kind::Note | Kind::NoteUse => FOOTNOTE,
            Kind::Link => LINK,
            _ => continue,
        };
        paint(mark.full.clone(), kind);
    }
    let mut data = Vec::new();
    let mut last = (0, 0);
    let mut line_start = 0;
    for (line, raw) in text.split_inclusive('\n').enumerate() {
        let content = raw.strip_suffix('\n').unwrap_or(raw);
        let content = content.strip_suffix('\r').unwrap_or(content);
        let mut start = line_start;
        for run in types
            .at(line_start..line_start + content.len())
            .chunk_by(|a, b| a == b)
        {
            let end = start + run.len();
            if let Some(kind) = run.first().filter(|kind| **kind != 0) {
                let (_, column) = lines.position(start);
                let (_, stop) = lines.position(end);
                let from = if line == last.0 { last.1 } else { 0 };
                data.push(weavon_data::concat_slices(&[
                    &(line - last.0).to_string(),
                    ",",
                    &(column - from).to_string(),
                    ",",
                    &(stop - column).to_string(),
                    ",",
                    &(kind - 1).to_string(),
                    ",0",
                ]));
                last = (line, column);
            }
            start = end;
        }
        line_start += raw.len();
    }
    weavon_data::concat3("{\"data\":[", &data.join(","), "]}")
}

impl Lsp<'_> {
    /// Returns the author and the year of each known citation, the start of
    /// each footnote, and a sign for each broken link to an indexed file.
    #[inline(never)]
    pub(super) fn inlay_hints(
        &self,
        uri: &str,
        range: Range<usize>,
        cancel: &CancelToken,
    ) -> Vec<String> {
        let Some(doc) = self.doc(uri) else {
            return Vec::new();
        };
        let entries = self.bibliography(uri, Some(cancel)).unwrap_or_default();
        let lines = doc.lines(self.utf8);
        let mut out = Vec::new();
        for mark in doc
            .marks
            .iter()
            .filter(|mark| range.contains(&mark.full.start))
        {
            let label = match mark.kind {
                Kind::Use => {
                    let Some(entry) = entries.iter().find(|entry| entry.key == mark.name) else {
                        continue;
                    };
                    // `Smith, Ann` gives `Smith`.
                    let author = entry.author.split(',').next().unwrap_or_default();
                    weavon_data::concat3(author, " ", &entry.year)
                }
                Kind::NoteUse => {
                    let mut notes = doc.marks.iter();
                    let note = notes.find(|note| note.kind == Kind::Note && note.name == mark.name);
                    let Some(note) = note else {
                        continue;
                    };
                    let line = doc.text.at(note.full.end..).lines().next();
                    let line = line.unwrap_or_default().trim_start_matches([']', ':', ' ']);
                    line.to_owned()
                }
                Kind::Link
                    if !mark.name.is_empty()
                        && !mark.file.is_empty()
                        && self.is_broken(doc, mark) =>
                {
                    "no target".to_owned()
                }
                _ => continue,
            };
            let label: String = label.trim().chars().take(MAX_HINT).collect();
            if !label.is_empty() {
                let (line, character) = lines.position(mark.full.end);
                out.push(say!(
                    r#"{"position":{"line":{},"character":{}},"label":{},"paddingLeft":true}"#,
                    &line.to_string(),
                    &character.to_string(),
                    &json_str(&label)
                ));
            }
        }
        out
    }
}
