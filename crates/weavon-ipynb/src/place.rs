//! The places of the JSON values of a notebook in its source text.

use std::ops::Range;
use weavon_ast::SortCold as _;
use weavon_ast::source::SourceSpan;
use weavon_core::shared::str_from;

/// The source text of one JSON value that the parser accepted. The place of
/// a value that does not exist, or that the reader does not track, is empty.
#[derive(Clone, Copy, Default)]
pub(crate) struct Place<'a> {
    at: usize,
    text: &'a str,
}

impl<'a> Place<'a> {
    pub(crate) fn new(text: &'a str) -> Self {
        Self { at: 0, text }.trim()
    }

    fn trim(self) -> Self {
        let text = self.text.trim_start();
        Self {
            at: self.at + self.text.len() - text.len(),
            text: text.trim_end(),
        }
    }

    fn part(self, range: Range<usize>) -> Self {
        Self {
            at: self.at + range.start,
            text: self.text.get(range).unwrap_or_default(),
        }
    }

    /// The keys and the values of an object, or the items of an array with
    /// empty keys.
    pub(crate) fn children(self) -> Vec<(&'a str, Self)> {
        let mut out = Vec::new();
        let (mut depth, mut start, mut key) = (0_usize, 0, "");
        let mut bytes = self.text.bytes().enumerate();
        while let Some((at, byte)) = bytes.next() {
            match byte {
                b'"' => {
                    while let Some((_, byte @ (b'\\' | 0..=b'!' | b'#'..))) = bytes.next() {
                        if byte == b'\\' {
                            bytes.next();
                        }
                    }
                }
                b'[' | b'{' => {
                    depth += 1;
                    if depth == 1 {
                        start = at + 1;
                    }
                }
                b':' if depth == 1 => {
                    key = self.part(start..at).trim().text.trim_matches('"');
                    start = at + 1;
                }
                b',' | b']' | b'}' => {
                    if depth == 1 {
                        out.push((key, self.part(start..at).trim()));
                        start = at + 1;
                    }
                    if byte != b',' {
                        depth = depth.saturating_sub(1);
                    }
                }
                _ => {}
            }
        }
        out
    }

    /// The keys and the values of an object, in the order of the keys.
    pub(crate) fn fields(self) -> Vec<(&'a str, Self)> {
        let mut fields = self.children();
        fields.sort_cold_by_key(|field| field.0);
        fields
    }

    pub(crate) fn get(self, key: &str) -> Self {
        field(&self.fields(), key)
    }

    pub(crate) fn span(self) -> Range<usize> {
        self.at..self.at + self.text.len()
    }

    /// The parts of the decoded text of a string, or of an array of strings.
    /// The decoded text starts with `prefix` bytes that the source text does
    /// not have.
    pub(crate) fn pieces(self, prefix: usize) -> Pieces {
        let mut pieces = Vec::new();
        let mut len = prefix;
        let lines = if self.text.starts_with('"') {
            vec![("", self)]
        } else {
            self.children()
        };
        for (_, line) in lines {
            let end = line.text.len().saturating_sub(1);
            let line = line.part(1..end.max(1));
            if pieces.is_empty() {
                pieces.push((prefix, line.at..line.at));
            }
            let mut at = 0;
            while at < line.text.len() {
                let rest = str_from(line.text, at);
                let (raw, text) = match rest.find('\\') {
                    Some(0) => escape(rest),
                    found => {
                        let plain = found.unwrap_or(rest.len());
                        (plain, plain)
                    }
                };
                len += text;
                pieces.push((len, line.at + at..line.at + at + raw));
                at += raw;
            }
        }
        Pieces(pieces)
    }
}

/// The first value of a key in the result of [`Place::fields`].
pub(crate) fn field<'a>(fields: &[(&str, Place<'a>)], key: &str) -> Place<'a> {
    let index = fields.partition_point(|field| field.0 < key);
    fields
        .get(index)
        .filter(|field| field.0 == key)
        .map_or_else(Place::default, |field| field.1)
}

/// The length of the escape at the start of `text`, and of its decoded text.
fn escape(text: &str) -> (usize, usize) {
    let Some(code) = text.strip_prefix("\\u") else {
        return (2, 1);
    };
    let code = code
        .get(..4)
        .and_then(|code| u16::from_str_radix(code, 16).ok());
    match code.unwrap_or_default() {
        0..0x80 => (6, 1),
        0x80..0x800 => (6, 2),
        0xD800..0xE000 => (12, 4),
        _ => (6, 3),
    }
}

/// The source range of each part of a decoded text, with the end of the part
/// in the text.
pub(crate) struct Pieces(Vec<(usize, Range<usize>)>);

impl Pieces {
    /// The source range of all of the text.
    pub(crate) fn all(&self) -> Range<usize> {
        let start = self.0.first().map_or(0, |piece| piece.1.start);
        start..self.0.last().map_or(0, |piece| piece.1.end)
    }

    fn source(&self, offset: usize, end: bool) -> usize {
        let index = self
            .0
            .partition_point(|piece| piece.0 < offset || piece.0 == offset && !end);
        let Some((text_end, source)) = self.0.get(index) else {
            return self.all().end;
        };
        if offset == *text_end {
            return source.end;
        }
        let before = index.checked_sub(1).and_then(|last| self.0.get(last));
        let start = before.map_or(0, |piece| piece.0);
        source.end.min(source.start + offset - start)
    }

    /// The source span of a span of the text.
    pub(crate) fn map(&self, span: SourceSpan) -> Range<usize> {
        let range = span.range();
        self.source(range.start, false)..self.source(range.end, true)
    }
}
