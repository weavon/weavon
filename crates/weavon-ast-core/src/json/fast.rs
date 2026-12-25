//! A one-pass decoder from Pandoc JSON text to the document model.
//!
//! The decoder reads the bytes one time and makes the document directly,
//! without the tape of the parser. It reads only the form that
//! `pandoc -t json` writes, with or without white space: `t` before `c` in
//! each constructor, the keys of a citation in the order of Pandoc, no
//! unknown keys, no escapes in a name, and no `c` in a constructor without
//! content. For all other text it gives `None`. The caller then reads the
//! text again with the tape parser and the typed decoders, which accept all
//! that Pandoc accepts and give the error texts of `aeson`.
//!
//! So the decoder must never accept text that the tape path refuses, and it
//! must make the same document as the tape path from the text that it accepts.

mod block;
mod inline;

use super::decimal::{Decimal, small_int};
use super::swar::{find_special, starts_with_5, starts_with_6, starts_with_10, starts_with_12};
use super::unescape::unescape;
use crate::{Attr, Block, Inline, MetaValue, OrderedMap, Pandoc, Target, Text};

/// The largest depth of arrays and objects that this decoder reads. The
/// decoder uses recursion, so a deeper document goes to the tape path, which
/// has small stack frames up to the default depth limit.
const MAX_DEPTH: usize = 128;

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

fn decode<'a, T: Default>(
    text: &'a str,
    max_depth: usize,
    read: fn(&mut Decoder<'a>, &mut T) -> Option<()>,
) -> Option<T> {
    let mut decoder = Decoder {
        text,
        bytes: text.as_bytes(),
        pos: 0,
        depth: 0,
        limit: max_depth.min(MAX_DEPTH),
        inlines: Vec::new(),
        blocks: Vec::new(),
    };
    let mut value = T::default();
    read(&mut decoder, &mut value)?;
    decoder.only_space_follows().then_some(value)
}

/// Each method reads one value. It puts the value into an empty value of the
/// caller, so that no value moves and one owner frees the parts after a stop.
struct Decoder<'a> {
    text: &'a str,
    bytes: &'a [u8],
    pos: usize,
    /// The number of open arrays and objects.
    depth: usize,
    limit: usize,
    /// The items of the open inline lists. The end of a list moves its items
    /// to a vector of the exact length, so no list vector grows.
    inlines: Vec<Inline>,
    /// The items of the open block lists.
    blocks: Vec<Block>,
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
    fn byte(&mut self, byte: u8) -> Option<()> {
        if self.peek() == Some(byte) {
            self.pos += 1;
            return Some(());
        }
        self.byte_after_space(byte)
    }

    #[cold]
    #[inline(never)]
    fn byte_after_space(&mut self, byte: u8) -> Option<()> {
        self.skip_space_slow();
        (self.peek() == Some(byte)).then(|| self.pos += 1)
    }

    /// Reads `text` when it is next, without white space before it.
    fn eat(&mut self, text: &[u8]) -> bool {
        let found = self.bytes[self.pos..].starts_with(text);
        if found {
            self.pos += text.len();
        }
        found
    }

    /// Reads the `[` or `{` of a new array or object.
    fn open(&mut self, byte: u8) -> Option<()> {
        if self.depth >= self.limit {
            return None;
        }
        self.depth += 1;
        self.byte(byte)
    }

    /// Reads the `]` or `}` of the last open array or object.
    fn close(&mut self, byte: u8) -> Option<()> {
        self.depth -= 1;
        self.byte(byte)
    }

    fn comma(&mut self) -> Option<()> {
        self.byte(b',')
    }

    /// Opens an array. Returns `false` for an empty array, which is then closed.
    #[inline(always)]
    fn start(&mut self) -> Option<bool> {
        if self.depth >= self.limit {
            return None;
        }
        if self.peek() == Some(b'[') {
            self.pos += 1;
        } else {
            self.byte_after_space(b'[')?;
        }
        self.skip_space();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Some(false);
        }
        self.depth += 1;
        Some(true)
    }

    /// Reads the text after an item of an array or an entry of an object:
    /// `true` for a comma, `false` for the end, which closes the container.
    fn more(&mut self, close: u8) -> Option<bool> {
        if self.peek() == Some(b',') {
            self.pos += 1;
            return Some(true);
        }
        if self.peek() == Some(close) {
            self.pos += 1;
            self.depth -= 1;
            return Some(false);
        }
        self.more_after_space(close)
    }

    #[cold]
    #[inline(never)]
    fn more_after_space(&mut self, close: u8) -> Option<bool> {
        self.skip_space_slow();
        if self.byte(b',').is_some() {
            return Some(true);
        }
        self.close(close)?;
        Some(false)
    }

    /// Reads an array and calls `item` for each item.
    fn items(&mut self, item: &mut dyn FnMut(&mut Self) -> Option<()>) -> Option<()> {
        if self.start()? {
            loop {
                item(self)?;
                if !self.more(b']')? {
                    break;
                }
            }
        }
        Some(())
    }

    /// Reads an array with `item` for each item.
    fn list<T: Default>(
        &mut self,
        out: &mut Vec<T>,
        item: fn(&mut Self, &mut T) -> Option<()>,
    ) -> Option<()> {
        self.items(&mut |decoder| {
            out.push(T::default());
            item(decoder, out.last_mut()?)
        })
    }

    fn text(&mut self, out: &mut Text) -> Option<()> {
        self.byte(b'"')?;
        *out = match self.rest_of_name() {
            Some(text) => Text::new(text),
            None => self.escaped()?,
        };
        Some(())
    }

    /// Reads a string literal without escapes.
    fn name(&mut self) -> Option<&'a str> {
        self.byte(b'"')?;
        self.rest_of_name()
    }

    /// Reads the text and the last quote of a string literal without escapes.
    /// For all other text it reads nothing.
    #[inline]
    fn rest_of_name(&mut self) -> Option<&'a str> {
        let end = find_special(self.bytes, self.pos)?;
        if self.bytes[end] != b'"' {
            return None;
        }
        // `self.pos` and `end` are next to ASCII bytes, so they are character boundaries.
        let name = self.text.get(self.pos..end);
        self.pos = end + 1;
        name
    }

    /// Reads the rest of a string literal with escapes, with the rules of the tape parser.
    #[cold]
    #[inline(never)]
    fn escaped(&mut self) -> Option<Text> {
        let start = self.pos;
        loop {
            let stop = find_special(self.bytes, self.pos)?;
            self.pos = stop + 1;
            match self.bytes[stop] {
                b'"' => return unescape(self.text.get(start..stop)?),
                b'\\' => self.pos += 1,
                _ => return None,
            }
        }
    }

    /// Reads a key and the `:` after it.
    fn key(&mut self) -> Option<&'a str> {
        let key = self.name()?;
        self.byte(b':')?;
        Some(key)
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
            _ => self.digits()?,
        }
        if self.peek() == Some(b'.') {
            self.pos += 1;
            self.digits()?;
        }
        if let Some(b'e' | b'E') = self.peek() {
            self.pos += 1;
            if let Some(b'+' | b'-') = self.peek() {
                self.pos += 1;
            }
            self.digits()?;
        }
        self.text.get(start..self.pos)
    }

    /// Reads one digit or more.
    fn digits(&mut self) -> Option<()> {
        let start = self.pos;
        while self.peek().is_some_and(|byte| byte.is_ascii_digit()) {
            self.pos += 1;
        }
        (self.pos > start).then_some(())
    }

    fn int(&mut self, out: &mut i64) -> Option<()> {
        if let [digit @ b'0'..=b'9', b',' | b']' | b'}', ..] = self.bytes[self.pos..] {
            self.pos += 1;
            *out = i64::from(digit - b'0');
            return Some(());
        }
        let text = self.number()?;
        *out = small_int(text).or_else(|| Decimal::parse(text).to_i64())?;
        Some(())
    }

    /// Reads a `Double` as the typed decoder does: a number, `null`, `"+inf"` or `"-inf"`.
    fn double(&mut self) -> Option<f64> {
        self.skip_space();
        match self.peek()? {
            b'n' => self.eat(b"null").then_some(f64::NAN),
            b'"' => match self.name()? {
                "+inf" => Some(f64::INFINITY),
                "-inf" => Some(f64::NEG_INFINITY),
                _ => None,
            },
            _ => self.number().map(|text| Decimal::parse(text).to_f64()),
        }
    }

    fn bool(&mut self) -> Option<bool> {
        self.skip_space();
        let value = self.eat(b"true");
        (value || self.eat(b"false")).then_some(value)
    }

    /// Reads the start of a constructor, `{"t":NAME`.
    fn tag(&mut self) -> Option<&'a str> {
        if self.depth < self.limit && starts_with_6(&self.bytes[self.pos..], br#"{"t":""#) {
            self.pos += 6;
            self.depth += 1;
            return self.rest_of_name();
        }
        self.open(b'{')?;
        if self.key()? != "t" {
            return None;
        }
        self.name()
    }

    /// Reads the text after the name of a constructor. It is `,"c":` before
    /// the content, or the `}` of a constructor without content.
    fn has_content(&mut self) -> Option<bool> {
        if starts_with_5(&self.bytes[self.pos..], br#","c":"#) {
            self.pos += 5;
            return Some(true);
        }
        let content = self.more(b'}')?;
        if content && self.key()? != "c" {
            return None;
        }
        Some(content)
    }

    /// Reads the `}` after the content of a constructor.
    fn end(&mut self) -> Option<()> {
        self.close(b'}')
    }

    /// Reads a constructor without content, as `{"t":NAME}`.
    fn bare(&mut self) -> Option<&'a str> {
        let name = self.tag()?;
        self.end()?;
        Some(name)
    }

    /// Reads an array of two texts.
    fn texts(&mut self, first: &mut Text, second: &mut Text) -> Option<()> {
        self.open(b'[')?;
        self.text(first)?;
        self.comma()?;
        self.text(second)?;
        self.close(b']')
    }

    fn attr(&mut self, out: &mut Attr) -> Option<()> {
        if self.depth + 2 <= self.limit && starts_with_10(&self.bytes[self.pos..], br#"["",[],[]]"#)
        {
            self.pos += 10;
            return Some(());
        }
        self.open(b'[')?;
        self.text(&mut out.id)?;
        self.comma()?;
        self.list(&mut out.classes, Self::text)?;
        self.comma()?;
        self.list(&mut out.attributes, |decoder, (key, value)| {
            decoder.texts(key, value)
        })?;
        self.close(b']')
    }

    /// Reads the `[`, an attribute and the `,` of an array of fields.
    fn open_attr(&mut self, attr: &mut Attr) -> Option<()> {
        if self.depth + 3 <= self.limit
            && starts_with_12(&self.bytes[self.pos..], br#"[["",[],[]],"#)
        {
            self.pos += 12;
            self.depth += 1;
            return Some(());
        }
        self.open(b'[')?;
        self.attr(attr)?;
        self.comma()
    }

    /// Reads a field array of two items: an attribute and a text.
    fn attr_text(&mut self, (attr, text): &mut (Attr, Text)) -> Option<()> {
        self.open_attr(attr)?;
        self.text(text)?;
        self.close(b']')
    }

    /// Reads a field array of two items: an attribute and inlines.
    fn attr_inlines(&mut self, (attr, inlines): &mut (Attr, Vec<Inline>)) -> Option<()> {
        self.open_attr(attr)?;
        self.inlines(inlines)?;
        self.close(b']')
    }

    /// Reads a field array of two items: an attribute and blocks.
    fn attr_blocks(&mut self, (attr, blocks): &mut (Attr, Vec<Block>)) -> Option<()> {
        self.open_attr(attr)?;
        self.blocks(blocks)?;
        self.close(b']')
    }

    /// Reads the fields of a link or an image.
    fn link(&mut self, link: &mut (Attr, Vec<Inline>, Target)) -> Option<()> {
        self.open_attr(&mut link.0)?;
        self.inlines(&mut link.1)?;
        self.comma()?;
        self.texts(&mut link.2.url, &mut link.2.title)?;
        self.close(b']')
    }
}
