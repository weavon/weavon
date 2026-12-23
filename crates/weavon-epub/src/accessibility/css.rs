//! Splits CSS text into its parts.

use std::borrow::Cow;

use weavon_core::shared::{str_from, str_range};

pub(super) struct Cursor<'a> {
    pub text: &'a str,
    pub at: usize,
}

impl<'a> Cursor<'a> {
    pub(super) fn new(text: &'a str) -> Self {
        Self { text, at: 0 }
    }

    fn byte(&self, at: usize) -> Option<u8> {
        self.text.as_bytes().get(at).copied()
    }

    /// Returns the text up to one of the ASCII characters `ends`, and moves
    /// after that character. A character in a string, a comment, parentheses
    /// or square brackets is not an end.
    pub(super) fn until_top_level(&mut self, ends: &[u8]) -> (&'a str, Option<u8>) {
        let start = self.at;
        let mut depth = 0usize;
        while let Some(byte) = self.byte(self.at) {
            if depth == 0 && ends.contains(&byte) {
                let text = str_range(self.text, start, self.at);
                self.at += 1;
                return (text, Some(byte));
            }
            match self.skip_part() {
                Part::Open => depth += 1,
                Part::Close => depth = depth.saturating_sub(1),
                Part::Comment | Part::Other => {}
            }
        }
        (str_from(self.text, start), None)
    }

    /// Moves after one string, comment, address, escape or other character.
    fn skip_part(&mut self) -> Part {
        let start = self.at;
        self.at += 1;
        let mut part = Part::Other;
        match self.byte(start) {
            Some(b'\\') => self.skip_escaped(),
            Some(quote @ (b'"' | b'\'')) => self.skip_string(quote),
            Some(b'/') if self.byte(self.at) == Some(b'*') => {
                let end = str_from(self.text, self.at + 1).find("*/");
                self.at = end.map_or(self.text.len(), |end| self.at + end + 3);
                part = Part::Comment;
            }
            Some(b'(') if self.is_address(start) => {
                self.skip_to(b")");
                self.at += 1;
            }
            Some(b'(' | b'[') => part = Part::Open,
            Some(b')' | b']') => part = Part::Close,
            _ => {}
        }
        self.at = self.at.min(self.text.len());
        part
    }

    /// Moves after the parentheses that open at the cursor.
    fn skip_parentheses(&mut self) {
        let mut depth = 0usize;
        while self.at < self.text.len() {
            match self.skip_part() {
                Part::Open => depth += 1,
                Part::Close => depth = depth.saturating_sub(1),
                Part::Comment | Part::Other => {}
            }
            if depth == 0 {
                return;
            }
        }
    }

    fn skip_escaped(&mut self) {
        self.at += if self.byte(self.at) == Some(b'\r') && self.byte(self.at + 1) == Some(b'\n') {
            2
        } else {
            1
        };
    }

    fn skip_to(&mut self, ends: &[u8]) {
        while let Some(byte) = self.byte(self.at)
            && !ends.contains(&byte)
        {
            self.at += 1;
            if byte == b'\\' {
                self.skip_escaped();
            }
        }
    }

    fn skip_string(&mut self, quote: u8) {
        // CSS ends a string without a closing quote at the line end.
        self.skip_to(&[quote, b'\n', b'\r', b'\x0c']);
        if self.byte(self.at) == Some(quote) {
            self.at += 1;
        }
    }

    /// Tells whether the parenthesis at `open` starts an address without
    /// quotes. Quotes and comment marks are plain characters in it.
    fn is_address(&self, open: usize) -> bool {
        let before = str_range(self.text, 0, open).as_bytes();
        let Some((before, name)) = before.split_last_chunk::<3>() else {
            return false;
        };
        name.eq_ignore_ascii_case(b"url")
            && !before.last().is_some_and(|byte| is_name_byte(*byte))
            && !str_from(self.text, open + 1)
                .trim_start()
                .starts_with(['"', '\''])
    }

    pub(super) fn next_rule_start(&mut self) -> Option<u8> {
        loop {
            let rest = str_from(self.text, self.at);
            let text = rest.trim_start();
            self.at += rest.len() - text.len();
            if text.starts_with("/*") {
                self.skip_part();
            } else if let Some(mark) = ["<!--", "-->"].iter().find(|mark| text.starts_with(**mark))
            {
                self.at += mark.len();
            } else {
                return text.bytes().next();
            }
        }
    }

    pub(super) fn skip_block(&mut self) {
        let mut depth = 1usize;
        while depth > 0 {
            match self.until_top_level(b"{}").1 {
                Some(b'{') => depth += 1,
                Some(_) => depth -= 1,
                None => return,
            }
        }
    }
}

enum Part {
    Open,
    Close,
    Comment,
    Other,
}

pub(super) fn replace_comments<'a>(text: &'a str, replacement: &str) -> Cow<'a, str> {
    if !text.contains("/*") {
        return Cow::Borrowed(text);
    }
    let mut out = String::new();
    let mut kept_from = 0;
    let mut cursor = Cursor::new(text);
    while cursor.at < text.len() {
        let start = cursor.at;
        if matches!(cursor.skip_part(), Part::Comment) {
            weavon_data::push2(&mut out, str_range(text, kept_from, start), replacement);
            kept_from = cursor.at;
        }
    }
    out.push_str(str_from(text, kept_from));
    Cow::Owned(out)
}

fn is_name_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_') || !byte.is_ascii()
}

pub(super) fn split_name(text: &str) -> (&str, &str) {
    let mut end = 0;
    let mut chars = text.char_indices();
    while let Some((at, c)) = chars.next() {
        if c == '\\' {
            chars.next();
        } else if c.is_ascii() && !is_name_byte(c as u8) {
            break;
        }
        end = at + c.len_utf8();
        if c == '\\' {
            end = text.len() - chars.as_str().len();
        }
    }
    (str_range(text, 0, end), str_from(text, end))
}

/// The words of a value. A function with its arguments is one word, and a word
/// can start directly after a function or before a `#`.
pub(super) fn words(value: &str) -> impl Iterator<Item = &str> {
    let mut rest = value;
    std::iter::from_fn(move || {
        rest = rest.trim_start_matches(|c: char| c.is_ascii_whitespace() || matches!(c, ',' | '/'));
        let first = rest.chars().next()?;
        let after = str_from(rest, first.len_utf8());
        let end = after.find(|c: char| {
            c.is_ascii_whitespace() || matches!(c, ',' | '/' | '#' | '(' | '"' | '\'')
        });
        let mut size = first.len_utf8() + end.unwrap_or(after.len());
        if str_from(rest, size).starts_with('(') {
            let mut cursor = Cursor {
                text: rest,
                at: size,
            };
            cursor.skip_parentheses();
            size = cursor.at;
        }
        let (word, after) = (str_range(rest, 0, size), str_from(rest, size));
        rest = after;
        Some(word)
    })
}
