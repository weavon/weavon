//! Byte scans of the plain text and tags that fill most documents.

use weavon_ast::slicing::SliceExt as _;
use weavon_core::shared::xml_scan::is_space;

/// Returns the index of the first byte that is in `stops`, or the length.
pub(super) fn find_any(bytes: &[u8], stops: [u8; 3]) -> usize {
    const LOW: u64 = 0x0101_0101_0101_0101;
    const HIGH: u64 = 0x8080_8080_8080_8080;
    let zero_byte = |word: u64| word.wrapping_sub(LOW) & !word;
    let [a, b, c] = stops.map(|stop| u64::from(stop) * LOW);
    let (words, tail) = bytes.as_chunks::<8>();
    for (index, word) in words.iter().enumerate() {
        let word = u64::from_le_bytes(*word);
        // The lowest marked byte is exact. A borrow can mark only later bytes.
        let found = (zero_byte(word ^ a) | zero_byte(word ^ b) | zero_byte(word ^ c)) & HIGH;
        if found != 0 {
            return index * 8 + found.trailing_zeros() as usize / 8;
        }
    }
    let found = tail.iter().position(|byte| stops.contains(byte));
    bytes.len() - tail.len() + found.unwrap_or(tail.len())
}

/// The byte range of an attribute in the input.
#[derive(Clone, Copy, Default)]
pub(super) struct AttrSpan {
    pub(super) name: (usize, usize),
    pub(super) value: (usize, usize),
    /// The value has a `&` or a `<`.
    pub(super) marked: bool,
}

/// A start tag with ASCII names and at most 8 attributes. The parser reads
/// each other tag with the full scanner, which also finds the syntax errors.
#[derive(Default)]
pub(super) struct PlainTag {
    pub(super) name_end: usize,
    pub(super) attrs: [AttrSpan; 8],
    pub(super) count: usize,
    pub(super) empty: bool,
    /// The index after `>`.
    pub(super) end: usize,
}

impl PlainTag {
    /// Reads the tag whose `<` is at `start`. Returns `None` when the tag is
    /// not plain.
    pub(super) fn read(&mut self, bytes: &[u8], start: usize) -> Option<()> {
        self.name_end = name_end(bytes, start + 1)?;
        self.count = 0;
        let mut at = self.name_end;
        loop {
            let after = skip_space(bytes, at);
            match bytes.get(after..)? {
                [b'>', ..] => {
                    self.empty = false;
                    self.end = after + 1;
                    return Some(());
                }
                [b'/', b'>', ..] => {
                    self.empty = true;
                    self.end = after + 2;
                    return Some(());
                }
                _ if after == at => return None,
                _ => {}
            }
            let slot = self.attrs.get_mut(self.count)?;
            let end = name_end(bytes, after)?;
            let equals = skip_space(bytes, end);
            if bytes.get(equals) != Some(&b'=') {
                return None;
            }
            let open = skip_space(bytes, equals + 1);
            let &quote @ (b'"' | b'\'') = bytes.get(open)? else {
                return None;
            };
            let value = open + 1;
            let mut close = value + find_any(bytes.at(value..), [quote, b'&', b'<']);
            let marked = *bytes.get(close)? != quote;
            if marked {
                close += find_any(bytes.at(close..), [quote; 3]);
                bytes.get(close)?;
            }
            *slot = AttrSpan {
                name: (after, end),
                value: (value, close),
                marked,
            };
            self.count += 1;
            at = close + 1;
        }
    }
}

fn skip_space(bytes: &[u8], mut at: usize) -> usize {
    while bytes.get(at).is_some_and(|&byte| is_space(byte)) {
        at += 1;
    }
    at
}

/// Returns the end of the ASCII XML name at `start`.
fn name_end(bytes: &[u8], start: usize) -> Option<usize> {
    if !matches!(bytes.get(start)?, b'a'..=b'z' | b'A'..=b'Z' | b'_' | b':') {
        return None;
    }
    let mut at = start + 1;
    while matches!(
        bytes.get(at)?,
        b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'_' | b':' | b'-' | b'.'
    ) {
        at += 1;
    }
    Some(at)
}
