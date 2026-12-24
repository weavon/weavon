//! A one-pass decoder from Pandoc JSON text to the document model.
//!
//! The decoder reads the bytes one time and makes the document directly,
//! without the tape of the parser. It reads only the form that
//! `pandoc -t json` writes: `t` before `c` in each constructor, each key of a
//! record one time, no unknown keys, and no `c` in a constructor without
//! content. For all other text it gives `None`. The caller then reads the
//! text again with the tape parser and the typed decoders, which accept all
//! that Pandoc accepts and give the error texts of `aeson`.
//!
//! So the decoder must never accept text that the tape path refuses, and it
//! must make the same document as the tape path from the text that it accepts.

mod block;
mod inline;

use std::borrow::Cow;

use super::decimal::{Decimal, small_int};
use super::swar::{special_bits, starts_with_6, starts_with_10};
use super::unescape::unescape;
use crate::{Attr, Block, Format, Inline, MetaValue, OrderedMap, Pandoc, Target, Text};

/// The largest depth of arrays and objects that this decoder reads. The
/// decoder uses recursion, so a deeper document goes to the tape path, which
/// has small stack frames up to the default depth limit.
const MAX_DEPTH: usize = 128;

/// Fast-path byte prefixes for compact `pandoc -t json` tags and common inlines.
/// Every cursor advance derives from the prefix length so pattern and advance
/// cannot diverge.
const COMPACT_TAG_OPEN: &[u8; 6] = br#"{"t":""#;
const COMPACT_TAG_CONTENT: &[u8; 6] = br#"","c":"#;
const INLINE_SPACE: &[u8; 13] = br#"{"t":"Space"}"#;
const INLINE_SOFTBREAK: &[u8; 17] = br#"{"t":"SoftBreak"}"#;
const COMMA_INLINE_SPACE: &[u8; 14] = br#",{"t":"Space"}"#;
const COMMA_INLINE_SOFTBREAK: &[u8; 18] = br#",{"t":"SoftBreak"}"#;
const INLINE_STR_QUOTE: &[u8; 16] = br#"{"t":"Str","c":""#;
const CLOSE_STR_COMMA_SPACE: &[u8; 16] = br#""},{"t":"Space"}"#;
const BLOCK_PARA: &[u8; 16] = br#"{"t":"Para","c":"#;
const BLOCK_PLAIN: &[u8; 17] = br#"{"t":"Plain","c":"#;
const EMPTY_ATTR_JSON: &[u8; 10] = br#"["",[],[]]"#;
const ROW_FAST_OPEN: &[u8; 13] = br#"[["",[],[]],["#;
const CELL_FAST_P1: &[u8; 16] = br#"[["",[],[]],{"t""#;
const CELL_FAST_P2: &[u8; 16] = br#":"AlignDefault"}"#;
const CELL_FAST_P3: &[u8; 6] = br#"},1,1,"#;
const CELL_PLAIN_OPEN: &[u8; 18] = br#"[{"t":"Plain","c":"#;

/// Returns the index of the first byte of `bytes` that ends the plain part
/// of a string: `"`, `\\` or a control character, which the tape parser
/// refuses.
#[inline]
fn string_stop(bytes: &[u8]) -> Option<usize> {
    super::swar::find_special(bytes, 0)
}

/// Reads a document. `None` means that the tape path must read the text.
pub fn decode_pandoc(text: &str, max_depth: usize) -> Option<Pandoc> {
    decode(text, max_depth, Decoder::pandoc)
}

/// Reads a map of metadata in the order of the text. The last of two equal
/// keys wins, at the position of the first one. `None` means that the tape
/// path must read the text.
pub fn decode_meta_map(text: &str, max_depth: usize) -> Option<OrderedMap<MetaValue>> {
    decode(text, max_depth, Decoder::ordered_meta_map)
}

fn decode<'a, T>(
    text: &'a str,
    max_depth: usize,
    read: fn(&mut Decoder<'a>) -> Option<T>,
) -> Option<T> {
    let mut decoder = Decoder {
        text,
        bytes: text.as_bytes(),
        pos: 0,
        depth: 0,
        limit: max_depth.min(MAX_DEPTH),
        inline_buffers: Vec::new(),
        block_buffers: Vec::new(),
    };
    let value = read(&mut decoder)?;
    decoder.only_space_follows().then_some(value)
}

struct Decoder<'a> {
    text: &'a str,
    bytes: &'a [u8],
    pos: usize,
    /// The number of open arrays and objects.
    depth: usize,
    limit: usize,
    /// Free buffers for the items of inline lists. A list fills one buffer
    /// and then moves the items to a vector of the exact length in one copy,
    /// so no list vector grows.
    inline_buffers: Vec<Vec<Inline>>,
    /// Free buffers for the items of block lists, as for `inline_buffers`.
    block_buffers: Vec<Vec<Block>>,
}

impl<'a> Decoder<'a> {
    #[inline]
    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    #[inline(always)]
    fn skip_space(&mut self) {
        if let Some(&b) = self.bytes.get(self.pos)
            && b <= b' '
        {
            self.skip_space_slow();
        }
    }

    #[cold]
    #[inline(never)]
    fn skip_space_slow(&mut self) {
        while let Some(b' ' | b'\n' | b'\r' | b'\t') = self.peek() {
            self.pos += 1;
        }
    }

    fn only_space_follows(&mut self) -> bool {
        self.skip_space();
        self.pos == self.bytes.len()
    }

    /// Reads `byte` after optional white space.
    #[inline(always)]
    fn byte(&mut self, byte: u8) -> Option<()> {
        if self.bytes.get(self.pos) == Some(&byte) {
            self.pos += 1;
            return Some(());
        }
        self.skip_space();
        if self.peek() == Some(byte) {
            self.pos += 1;
            Some(())
        } else {
            None
        }
    }

    /// Reads the `[` or `{` of a new array or object.
    #[inline(always)]
    fn open(&mut self, byte: u8) -> Option<()> {
        if self.depth >= self.limit {
            return None;
        }
        self.byte(byte)?;
        self.depth += 1;
        Some(())
    }

    /// Reads the `]` or `}` of the last open array or object.
    #[inline(always)]
    fn close(&mut self, byte: u8) -> Option<()> {
        self.byte(byte)?;
        self.depth -= 1;
        Some(())
    }

    #[inline(always)]
    fn comma(&mut self) -> Option<()> {
        self.byte(b',')
    }

    /// Opens an array. Returns `false` for an empty array, which is then closed.
    #[inline(always)]
    fn start(&mut self) -> Option<bool> {
        self.open(b'[')?;
        match self.bytes.get(self.pos) {
            Some(b']') => {
                self.pos += 1;
                self.depth -= 1;
                return Some(false);
            }
            Some(&b) if b > b' ' => return Some(true),
            _ => {}
        }
        self.skip_space();
        if self.peek() == Some(b']') {
            self.pos += 1;
            self.depth -= 1;
            return Some(false);
        }
        Some(true)
    }

    /// Reads the text after an item of an array or an entry of an object:
    /// `true` for a comma, `false` for the end, which closes the container.
    #[inline(always)]
    fn more(&mut self, close: u8) -> Option<bool> {
        match self.bytes.get(self.pos) {
            Some(b',') => {
                self.pos += 1;
                return Some(true);
            }
            Some(&byte) if byte == close => {
                self.pos += 1;
                self.depth -= 1;
                return Some(false);
            }
            _ => {}
        }
        self.skip_space();
        match self.peek() {
            Some(b',') => {
                self.pos += 1;
                Some(true)
            }
            Some(byte) if byte == close => {
                self.pos += 1;
                self.depth -= 1;
                Some(false)
            }
            _ => None,
        }
    }

    /// Reads an array with `item` for each item.
    fn list<T>(&mut self, mut item: impl FnMut(&mut Self) -> Option<T>) -> Option<Vec<T>> {
        let mut out = Vec::new();
        if self.start()? {
            loop {
                out.push(item(self)?);
                if !self.more(b']')? {
                    break;
                }
            }
        }
        Some(out)
    }

    /// Reads a string literal with the rules of the tape parser.
    fn string(&mut self) -> Option<Cow<'a, str>> {
        self.byte(b'"')?;
        let start = self.pos;
        let mut escaped = false;
        loop {
            self.pos += string_stop(self.bytes.get(self.pos..)?)?;
            match self.peek()? {
                b'"' => break,
                b'\\' => {
                    escaped = true;
                    self.pos += 2;
                }
                _ => return None,
            }
        }
        // `start` and `self.pos` are next to ASCII bytes, so they are character boundaries.
        let raw = self.text.get(start..self.pos)?;
        self.pos += 1;
        if escaped {
            unescape(raw).map(|t| Cow::Owned(t.into_string()))
        } else {
            Some(Cow::Borrowed(raw))
        }
    }

    fn text(&mut self) -> Option<Text> {
        if self.bytes.get(self.pos) == Some(&b'"') {
            self.pos += 1;
        } else {
            self.byte(b'"')?;
        }
        let start = self.pos;
        #[cfg(target_endian = "little")]
        if let Some((first, _)) = self.bytes[start..].split_first_chunk::<8>() {
            let mask = special_bits(u64::from_ne_bytes(*first));
            if mask != 0 {
                let end = start + ((mask.trailing_zeros() as usize) >> 3);
                if self.bytes[end] == b'"' {
                    let raw = self.text.get(start..end)?;
                    self.pos = end + 1;
                    return Some(Text::new(raw));
                }
            }
        }
        let mut escaped = false;
        loop {
            self.pos += string_stop(self.bytes.get(self.pos..)?)?;
            match self.peek()? {
                b'"' => break,
                b'\\' => {
                    escaped = true;
                    self.pos += 2;
                }
                _ => return None,
            }
        }
        // `start` and `self.pos` are next to ASCII bytes, so they are character boundaries.
        let raw = self.text.get(start..self.pos)?;
        self.pos += 1;
        if escaped {
            unescape(raw)
        } else {
            Some(Text::new(raw))
        }
    }

    /// Reads a key and the `:` after it. The key must be `name`.
    fn key(&mut self, name: &str) -> Option<()> {
        if self.string()? != name {
            return None;
        }
        self.byte(b':')
    }

    /// Reads a number literal with the rules of the tape parser and returns its text.
    fn number(&mut self) -> Option<&'a str> {
        self.skip_space();
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        match self.peek()? {
            b'0' => {
                self.pos += 1;
                if self.peek().is_some_and(|byte| byte.is_ascii_digit()) {
                    return None;
                }
            }
            b'1'..=b'9' => self.digits(),
            _ => return None,
        }
        if self.peek() == Some(b'.') {
            self.pos += 1;
            self.required_digits()?;
        }
        if let Some(b'e' | b'E') = self.peek() {
            self.pos += 1;
            if let Some(b'+' | b'-') = self.peek() {
                self.pos += 1;
            }
            self.required_digits()?;
        }
        self.text.get(start..self.pos)
    }

    fn digits(&mut self) {
        while self.peek().is_some_and(|byte| byte.is_ascii_digit()) {
            self.pos += 1;
        }
    }

    fn required_digits(&mut self) -> Option<()> {
        if !self.peek()?.is_ascii_digit() {
            return None;
        }
        self.digits();
        Some(())
    }

    #[inline]
    fn int(&mut self) -> Option<i64> {
        self.skip_space();
        if let Some(&b) = self.bytes.get(self.pos)
            && b.is_ascii_digit()
            && matches!(self.bytes.get(self.pos + 1), Some(b',' | b']' | b'}'))
        {
            self.pos += 1;
            return Some(i64::from(b - b'0'));
        }
        let text = self.number()?;
        small_int(text).or_else(|| Decimal::parse(text).to_i64())
    }

    /// Reads a `Double` as the typed decoder does: a number, `null`, `"+inf"` or `"-inf"`.
    fn double(&mut self) -> Option<f64> {
        self.skip_space();
        match self.peek()? {
            b'n' => {
                self.word(b"null")?;
                Some(f64::NAN)
            }
            b'"' => match &*self.string()? {
                "+inf" => Some(f64::INFINITY),
                "-inf" => Some(f64::NEG_INFINITY),
                _ => None,
            },
            _ => self.number().map(|text| Decimal::parse(text).to_f64()),
        }
    }

    fn word(&mut self, word: &[u8]) -> Option<()> {
        self.skip_space();
        if !self.bytes.get(self.pos..)?.starts_with(word) {
            return None;
        }
        self.pos += word.len();
        Some(())
    }

    fn bool(&mut self) -> Option<bool> {
        self.skip_space();
        match self.peek()? {
            b't' => self.word(b"true").map(|()| true),
            b'f' => self.word(b"false").map(|()| false),
            _ => None,
        }
    }

    /// Reads `{"t":NAME` and the end of the object or `,"c":`. Returns the
    /// name and `true` when the content follows; the caller then reads it and
    /// calls `end`.
    fn tag(&mut self) -> Option<(Cow<'a, str>, bool)> {
        if let Some(found) = self.compact_tag() {
            return Some(found);
        }
        self.open(b'{')?;
        self.key("t")?;
        let name = self.string()?;
        if self.more(b'}')? {
            self.key("c")?;
            Some((name, true))
        } else {
            Some((name, false))
        }
    }

    /// Reads `{"t":"NAME"}` or `{"t":"NAME","c":` without white space and
    /// without escapes in the name, the form of `pandoc -t json`. Gives
    /// `None` and reads nothing for all other text.
    #[inline]
    fn compact_tag(&mut self) -> Option<(Cow<'a, str>, bool)> {
        if self.depth >= self.limit {
            return None;
        }
        self.skip_space();
        let tail = self.bytes.get(self.pos..)?;
        if !starts_with_6(tail, COMPACT_TAG_OPEN) {
            return None;
        }
        let start = self.pos + 6;
        let end = start + string_stop(&tail[6..])?;
        let after_name = self.bytes.get(end..)?;
        let (content, next) =
            if after_name.len() >= 2 && after_name[0] == b'"' && after_name[1] == b'}' {
                (false, end + 2)
            } else if starts_with_6(after_name, COMPACT_TAG_CONTENT) {
                (true, end + 6)
            } else {
                return None;
            };
        // `start` and `end` are next to ASCII bytes, so they are character boundaries.
        let name = self.text.get(start..end)?;
        self.pos = next;
        if content {
            self.depth += 1;
        }
        Some((Cow::Borrowed(name), content))
    }

    /// Reads the `}` after the content of a constructor.
    fn end(&mut self) -> Option<()> {
        self.close(b'}')
    }

    /// Reads a constructor without content, as `{"t":NAME}`.
    fn bare(&mut self) -> Option<Cow<'a, str>> {
        match self.tag()? {
            (name, false) => Some(name),
            (_, true) => None,
        }
    }

    fn pair(&mut self) -> Option<(Text, Text)> {
        self.open(b'[')?;
        let first = self.text()?;
        self.comma()?;
        let second = self.text()?;
        self.close(b']')?;
        Some((first, second))
    }

    fn attr(&mut self) -> Option<Attr> {
        if self.depth + 2 <= self.limit
            && self
                .bytes
                .get(self.pos..)
                .is_some_and(|tail| starts_with_10(tail, EMPTY_ATTR_JSON))
        {
            self.pos += 10;
            return Some(Attr::default());
        }
        self.open(b'[')?;
        let id = self.text()?;
        self.comma()?;
        let classes = self.list(Self::text)?;
        self.comma()?;
        let attributes = self.list(Self::pair)?;
        self.close(b']')?;
        Some(Attr {
            id,
            classes,
            attributes,
        })
    }

    /// Reads a field array of two items: an attribute and a text.
    fn attr_text(&mut self) -> Option<(Attr, Text)> {
        self.open(b'[')?;
        let attr = self.attr()?;
        self.comma()?;
        let text = self.text()?;
        self.close(b']')?;
        Some((attr, text))
    }

    /// Reads a field array of two items: a format and a text.
    fn format_text(&mut self) -> Option<(Format, Text)> {
        self.open(b'[')?;
        let format = Format(self.text()?);
        self.comma()?;
        let text = self.text()?;
        self.close(b']')?;
        Some((format, text))
    }

    /// Reads a field array of two items: an attribute and inlines.
    fn attr_inlines(&mut self) -> Option<(Attr, Vec<Inline>)> {
        self.open(b'[')?;
        let attr = self.attr()?;
        self.comma()?;
        let inlines = self.inlines()?;
        self.close(b']')?;
        Some((attr, inlines))
    }

    /// Reads a field array of two items: an attribute and blocks.
    fn attr_blocks(&mut self) -> Option<(Attr, Vec<Block>)> {
        self.open(b'[')?;
        let attr = self.attr()?;
        self.comma()?;
        let blocks = self.blocks()?;
        self.close(b']')?;
        Some((attr, blocks))
    }

    /// Reads the fields of a link or an image.
    fn link(&mut self) -> Option<(Attr, Vec<Inline>, Target)> {
        self.open(b'[')?;
        let attr = self.attr()?;
        self.comma()?;
        let inlines = self.inlines()?;
        self.comma()?;
        let (url, title) = self.pair()?;
        self.close(b']')?;
        Some((attr, inlines, Target { url, title }))
    }
}
