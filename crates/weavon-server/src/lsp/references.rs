use weavon::FormatId;
use weavon_ast::slicing::SliceExt as _;

/// The deepest heading level. A heading below it has this level.
pub(super) const MAX_LEVEL: usize = 6;

/// A heading of a source text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Heading {
    pub(crate) level: usize,
    /// The identifier that the reader gives the heading.
    pub(crate) id: String,
    pub(crate) title: String,
    /// The byte range of the heading line (both lines of a setext heading).
    pub(crate) start: usize,
    pub(crate) end: usize,
}

/// Returns the byte offset of the end of a section: the start of the next
/// heading that is not below its heading, or else the end of the text.
pub(super) fn section_end(heads: &[Heading], index: usize, text_end: usize) -> usize {
    let level = heads.at(index).level;
    let mut after = heads.at(index + 1..).iter();
    let next = after.find(|next| next.level <= level);
    next.map_or(text_end, |next| next.start)
}

/// Returns the ATX and setext headings of Markdown text, outside YAML
/// front matter and fenced code.
pub(crate) fn headings(text: &str) -> Vec<Heading> {
    outline(text, None)
}

/// Returns the headings of a text. The formats without a rule of their own
/// have the rules of Markdown.
pub(super) fn outline(text: &str, format: Option<FormatId>) -> Vec<Heading> {
    // The marker of a heading line, or 0, and the underlines of a title. The
    // level of a reStructuredText heading is the rank of its underline.
    let (marker, mut underlines) = match format {
        Some(FormatId::Org) => (b'*', Vec::new()),
        Some(FormatId::Asciidoc | FormatId::Mediawiki | FormatId::Typst) => (b'=', Vec::new()),
        Some(FormatId::Rst) => (0, Vec::new()),
        _ => (b'#', b"=-".to_vec()),
    };
    let markdown = marker == b'#';
    let mut out = Vec::new();
    let mut end_marker = "";
    let mut previous = (0, "");
    let mut offset = 0;
    for (index, raw) in text.split_inclusive('\n').enumerate() {
        let start = offset;
        offset += raw.len();
        let line = raw.trim_end_matches(['\n', '\r']);
        let trimmed = line.trim();
        if !end_marker.is_empty() {
            if trimmed.starts_with(end_marker) || end_marker == "---" && line == "..." {
                end_marker = "";
            }
            continue;
        }
        if markdown {
            let fence = |mark: &&str| trimmed.starts_with(*mark);
            end_marker = ["```", "~~~"].into_iter().find(fence).unwrap_or_default();
            if index == 0 && line == "---" {
                end_marker = line;
            }
            if !end_marker.is_empty() {
                previous = (0, "");
                continue;
            }
        }
        let first = trimmed.bytes().next().unwrap_or_default();
        let run = trimmed.bytes().take_while(|byte| *byte == first).count();
        let rest = trimmed.at(run..);
        let indent = line.len() - line.trim_start().len();
        let mut found = None;
        if first == marker {
            let level = if markdown {
                run <= 6 && indent < 4 && (rest.is_empty() || rest.starts_with(char::is_whitespace))
            } else {
                indent == 0 && rest.starts_with(' ')
            };
            if level {
                let attributes = rest.rfind(" {").filter(|_| markdown && rest.ends_with('}'));
                let title = rest.at(..attributes.unwrap_or(rest.len())).trim_end();
                let title = title.trim_end_matches(['#', '=']);
                found = Some((run, start, title));
            }
        } else if first.is_ascii_punctuation() && run == trimmed.len() && indent < 4 {
            let title: &str = previous.1;
            let mut rank = underlines.iter().position(|byte| *byte == first);
            if marker == 0 && run >= title.chars().count() && title.contains(char::is_alphanumeric)
            {
                rank = rank.or_else(|| {
                    underlines.push(first);
                    Some(underlines.len() - 1)
                });
            }
            found = rank
                .filter(|_| !title.is_empty())
                .map(|rank| (rank + 1, previous.0, title));
        }
        previous = (start, trimmed);
        if let Some((level, start, title)) = found {
            out.push(Heading {
                level: level.min(MAX_LEVEL),
                id: String::new(),
                title: title.trim().to_owned(),
                start,
                end: offset - raw.len() + line.len(),
            });
            previous = (0, "");
        }
    }
    out
}

/// One BibTeX entry.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct BibEntry {
    pub(crate) key: String,
    /// The byte offset of the key.
    pub(crate) start: usize,
    pub(crate) title: String,
    pub(crate) author: String,
    pub(crate) year: String,
}

/// Returns the entries of BibTeX or BibLaTeX text, without `@string`,
/// `@preamble` and `@comment`.
pub(crate) fn bib_entries(text: &str) -> Vec<BibEntry> {
    let mut out = Vec::new();
    for (at, _) in text.match_indices('@') {
        let rest = text.at(at + 1..);
        let Some(open) = rest.find(['{', '(']) else {
            continue;
        };
        let kind = rest.at(..open).trim();
        if kind.is_empty()
            || !kind.bytes().all(|b| b.is_ascii_alphabetic())
            || ["string", "preamble", "comment"]
                .iter()
                .any(|k| kind.eq_ignore_ascii_case(k))
        {
            continue;
        }
        let body = rest.at(open + 1..);
        let end = body.find("\n@").unwrap_or(body.len());
        let entry = body.at(..end);
        let Some(comma) = entry.find(',') else {
            continue;
        };
        let key = entry.at(..comma).trim();
        if key.is_empty() || key.contains(char::is_whitespace) {
            continue;
        }
        let fields = entry.at(comma..);
        out.push(BibEntry {
            key: key.to_owned(),
            start: text.len() - body.len() + entry.len() - entry.trim_start().len(),
            title: bib_field(fields, "title"),
            author: bib_field(fields, "author"),
            year: bib_field(fields, "year"),
        });
    }
    out
}

fn bib_field(fields: &str, name: &str) -> String {
    let lower = fields.to_ascii_lowercase();
    let mut from = 0;
    while let Some(found) = lower.at(from..).find(name) {
        let at = from + found;
        from = at + name.len();
        let before = lower.at(..at).chars().next_back();
        let after = lower.at(from..).trim_start();
        if !before.is_some_and(|c| c == ',' || c.is_whitespace()) || !after.starts_with('=') {
            continue;
        }
        let value = after.at(1..).trim_start();
        let offset = fields.len() - value.len();
        let value = fields.at(offset..);
        let text = match value.chars().next() {
            Some('{') => {
                let mut depth = 0;
                let end = value
                    .char_indices()
                    .find(|&(_, c)| {
                        depth += i32::from(c == '{') - i32::from(c == '}');
                        depth == 0
                    })
                    .map_or(value.len(), |(i, _)| i);
                value.at(1..end)
            }
            Some('"') => value.at(1..).split('"').next().unwrap_or_default(),
            _ => value.split([',', '\n', '}']).next().unwrap_or_default(),
        };
        return text
            .replace(['{', '}'], "")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
    }
    String::new()
}
