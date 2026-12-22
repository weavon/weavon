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
    BibReader { text, at: 0 }.collect()
}

/// Reads the entries of BibTeX text one after the other. Each step moves
/// `at` forward, so the full read takes linear time. An entry without its
/// closing delimiter ends before the next line that starts an entry.
pub(super) struct BibReader<'t> {
    pub(super) text: &'t str,
    pub(super) at: usize,
}

impl<'t> BibReader<'t> {
    fn peek(&self) -> Option<u8> {
        self.text.as_bytes().get(self.at).copied()
    }

    fn skip(&mut self, wanted: impl Fn(u8) -> bool) -> &'t str {
        let start = self.at;
        while self.peek().is_some_and(&wanted) {
            self.at += 1;
        }
        self.text.at(start..self.at)
    }

    /// Reads `@kind{` or `@kind(` and returns the kind.
    fn header(&mut self) -> Option<&'t str> {
        self.at += 1;
        self.skip(|byte| byte.is_ascii_whitespace());
        let kind = self.skip(|byte| byte.is_ascii_alphabetic());
        self.skip(|byte| byte.is_ascii_whitespace());
        if kind.is_empty() || !matches!(self.peek(), Some(b'{' | b'(')) {
            return None;
        }
        self.at += 1;
        Some(kind)
    }

    /// Returns `true` at an `@` that starts an entry.
    fn at_header(&self) -> bool {
        let mut ahead = BibReader { ..*self };
        self.peek() == Some(b'@') && ahead.header().is_some()
    }

    /// Returns `true` at an entry that is the first text of its line.
    fn at_next_entry(&self) -> bool {
        self.at_header() && {
            let before = self.text.at(..self.at).trim_end_matches([' ', '\t']);
            before.is_empty() || before.ends_with('\n')
        }
    }

    fn key(&mut self) -> Option<&'t str> {
        let start = self.at;
        while self
            .peek()
            .is_some_and(|byte| !byte.is_ascii_whitespace() && !matches!(byte, b',' | b'{' | b'}'))
            && !self.at_header()
        {
            self.at += 1;
        }
        let key = self.text.at(start..self.at);
        self.skip(|byte| byte.is_ascii_whitespace());
        (!key.is_empty() && !key.starts_with('@') && self.peek() == Some(b',')).then_some(key)
    }

    /// Reads a value in braces or quotation marks, or a value that ends at a
    /// comma, a line end or `close`.
    fn value(&mut self, close: u8) -> &'t str {
        let open = self.peek().filter(|byte| matches!(byte, b'{' | b'"'));
        self.at += usize::from(open.is_some());
        let start = self.at;
        let mut depth = 0_usize;
        while let Some(byte) = self.peek().filter(|_| !self.at_next_entry()) {
            let last = match open {
                Some(b'{') => byte == b'}',
                Some(_) => byte == b'"',
                None => matches!(byte, b',' | b'\n' | b'}') || byte == close,
            };
            if last && depth == 0 {
                let value = self.text.at(start..self.at);
                self.at += usize::from(open.is_some());
                return value;
            }
            match byte {
                b'{' => depth += 1,
                b'}' => depth = depth.saturating_sub(1),
                _ => {}
            }
            self.at += 1;
        }
        self.text.at(start..self.at)
    }
}

impl Iterator for BibReader<'_> {
    type Item = BibEntry;

    fn next(&mut self) -> Option<BibEntry> {
        loop {
            self.at += self.text.at(self.at..).find('@')?;
            let Some(kind) = self.header() else {
                continue;
            };
            if ["string", "preamble", "comment"]
                .iter()
                .any(|other| kind.eq_ignore_ascii_case(other))
            {
                continue;
            }
            let close = if self.text.at(..self.at).ends_with('(') {
                b')'
            } else {
                b'}'
            };
            self.skip(|byte| byte.is_ascii_whitespace());
            let start = self.at;
            let Some(key) = self.key() else {
                continue;
            };
            let mut entry = BibEntry {
                key: key.to_owned(),
                start,
                ..BibEntry::default()
            };
            while let Some(byte) = self.peek().filter(|_| !self.at_next_entry()) {
                if byte == close {
                    self.at += 1;
                    break;
                }
                if matches!(byte, b'{' | b'"') {
                    self.value(close);
                    continue;
                }
                let name =
                    self.skip(|byte| !byte.is_ascii_whitespace() && !b",=#@{}()\"".contains(&byte));
                if name.is_empty() {
                    self.at += 1;
                    continue;
                }
                self.skip(|byte| byte.is_ascii_whitespace());
                if self.peek() != Some(b'=') {
                    continue;
                }
                self.at += 1;
                self.skip(|byte| byte.is_ascii_whitespace());
                let value = self.value(close);
                let field = match name {
                    name if name.eq_ignore_ascii_case("title") => &mut entry.title,
                    name if name.eq_ignore_ascii_case("author") => &mut entry.author,
                    name if name.eq_ignore_ascii_case("year") => &mut entry.year,
                    _ => continue,
                };
                if field.is_empty() {
                    let words = value.replace(['{', '}'], "");
                    *field = words.split_whitespace().collect::<Vec<_>>().join(" ");
                }
            }
            return Some(entry);
        }
    }
}
