use std::rc::Rc;

use crate::budget::{Lease, Meter};
use crate::error::Halt;
use crate::store::Vars;
use crate::token::{Cat, Name, Names, Token};

/// The state of the tokenizer in a line, from the TeXbook, chapter 8.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum State {
    #[default]
    NewLine,
    MidLine,
    SkipBlanks,
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum Lexed {
    Token(Token),
    Invalid(char),
    EndOfLine,
}

#[derive(Debug, Default)]
pub(crate) struct Line {
    chars: Vec<char>,
    at: usize,
    state: State,
}

impl Line {
    /// Replaces the line. The spaces at the end of `text` go away, and
    /// `end` is the character of `\endlinechar`.
    pub(crate) fn load(&mut self, text: impl Iterator<Item = char>, end: Option<char>) {
        self.chars.clear();
        self.chars.extend(text);
        while self.chars.last() == Some(&' ') {
            self.chars.pop();
        }
        self.chars.extend(end);
        self.at = 0;
        self.state = State::NewLine;
    }

    /// Returns the next character with its category. The notation `^^` is one
    /// character, and its result can start the notation again.
    fn current(&mut self, vars: &Vars) -> Option<(char, Cat)> {
        loop {
            let ch = *self.chars.get(self.at)?;
            let cat = vars.cat(ch);
            if cat != Cat::Superscript {
                return Some((ch, cat));
            }
            let Some((decoded, width)) = decode_hats(&self.chars[self.at..]) else {
                return Some((ch, cat));
            };
            self.at += width - 1;
            self.chars[self.at] = decoded;
        }
    }

    pub(crate) fn next(&mut self, vars: &Vars, names: &mut Names) -> Result<Lexed, Halt> {
        while let Some((ch, cat)) = self.current(vars) {
            self.at += 1;
            let state = std::mem::replace(&mut self.state, State::MidLine);
            let token = match cat {
                Cat::Escape => Token::name(self.control_sequence(vars, names)?),
                Cat::Active => Token::name(names.active(ch)?),
                Cat::Space if state == State::MidLine => {
                    self.state = State::SkipBlanks;
                    Token::SPACE
                }
                Cat::Space | Cat::Ignored => {
                    self.state = state;
                    continue;
                }
                Cat::Comment | Cat::EndOfLine => {
                    self.at = self.chars.len();
                    match (cat, state) {
                        (Cat::EndOfLine, State::NewLine) => Token::name(names.par),
                        (Cat::EndOfLine, State::MidLine) => Token::SPACE,
                        _ => break,
                    }
                }
                Cat::Invalid => {
                    self.state = state;
                    return Ok(Lexed::Invalid(ch));
                }
                _ => Token::char(ch, cat),
            };
            return Ok(Lexed::Token(token));
        }
        Ok(Lexed::EndOfLine)
    }

    fn control_sequence(&mut self, vars: &Vars, names: &mut Names) -> Result<Name, Halt> {
        let mut text = String::new();
        while let Some((ch, cat)) = self.current(vars) {
            if cat != Cat::Letter {
                if text.is_empty() {
                    text.push(ch);
                    self.at += 1;
                    if cat != Cat::Space {
                        return names.intern(&text);
                    }
                }
                break;
            }
            text.push(ch);
            self.at += 1;
        }
        if !text.is_empty() {
            self.state = State::SkipBlanks;
        }
        names.intern(&text)
    }

    pub(crate) fn rest(&mut self) -> impl Iterator<Item = char> + '_ {
        let start = std::mem::replace(&mut self.at, self.chars.len());
        self.chars[start..].iter().copied()
    }
}

/// Decodes `^^` with two hexadecimal digits or with one ASCII character.
/// Returns the character and the number of characters of the notation.
fn decode_hats(chars: &[char]) -> Option<(char, usize)> {
    let [first, second, code, ..] = chars else {
        return None;
    };
    if first != second || !code.is_ascii() {
        return None;
    }
    let digit = |ch: &char| ch.to_digit(16).filter(|_| !ch.is_ascii_uppercase());
    if let (Some(high), Some(low)) = (digit(code), chars.get(3).and_then(digit)) {
        return Some((char::from((high * 16 + low) as u8), 4));
    }
    Some((char::from(*code as u8 ^ 0x40), 3))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Origin {
    File,
    Tokens,
}

/// How the engine turns the bytes of a file into characters.
///
/// The LaTeX kernel needs [`Encoding::Bytes`]. It has its own macros for UTF-8,
/// and they read one byte at a time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Encoding {
    /// The file is UTF-8. A line that is not valid UTF-8 has one character
    /// from U+0000 to U+00FF for each byte.
    #[default]
    Utf8,
    /// Each byte is one character from U+0000 to U+00FF, as in a TeX with
    /// 8-bit characters.
    Bytes,
}

impl Encoding {
    pub(crate) fn to_file_bytes(self, text: String) -> Vec<u8> {
        match self {
            Encoding::Utf8 => text.into_bytes(),
            Encoding::Bytes => text.chars().map(|ch| ch as u8).collect(),
        }
    }

    pub(crate) fn to_host_text(self, text: String) -> String {
        if self == Encoding::Utf8 || text.is_ascii() {
            return text;
        }
        String::from_utf8(self.to_file_bytes(text.clone())).unwrap_or(text)
    }
}

/// The byte that ends a line in a source of [`Origin::Tokens`]. No UTF-8 text
/// has it, so each character can be a part of a line.
pub(crate) const TOKENS_LINE_END: u8 = 0xff;

#[derive(Debug)]
pub(crate) struct Source {
    pub(crate) name: Rc<str>,
    pub(crate) origin: Origin,
    pub(crate) line: Line,
    pub(crate) number: u32,
    /// `\endinput` ends the file after the current line.
    pub(crate) ended: bool,
    pub(crate) everyeof_done: bool,
    text: Rc<[u8]>,
    at: usize,
    encoding: Encoding,
    _lease: Lease,
}

impl Source {
    pub(crate) fn new(
        name: Rc<str>,
        origin: Origin,
        text: Rc<[u8]>,
        encoding: Encoding,
        meter: &Meter,
    ) -> Result<Source, Halt> {
        // One line can have all characters of the text.
        let size = text.len().saturating_mul(1 + size_of::<char>());
        Ok(Source {
            _lease: meter.lease(size.saturating_add(name.len()))?,
            name,
            origin,
            line: Line::default(),
            number: 0,
            ended: false,
            everyeof_done: false,
            text,
            at: 0,
            encoding,
        })
    }

    pub(crate) fn into_text(self) -> Rc<[u8]> {
        self.text
    }

    pub(crate) fn size(&self) -> usize {
        self.text.len()
    }

    pub(crate) fn next_line(&mut self, end: Option<char>) -> Option<usize> {
        if self.at >= self.text.len() {
            return None;
        }
        let rest = &self.text[self.at..];
        let size = rest
            .iter()
            .position(|byte| match self.origin {
                Origin::File => matches!(byte, b'\n' | b'\r'),
                Origin::Tokens => *byte == TOKENS_LINE_END,
            })
            .unwrap_or(rest.len());
        self.at += size
            + if rest[size..].starts_with(b"\r\n") {
                2
            } else {
                1
            };
        self.number += 1;
        let line = &rest[..size];
        match std::str::from_utf8(line) {
            Ok(text) if self.encoding == Encoding::Utf8 => self.line.load(text.chars(), end),
            _ => self
                .line
                .load(line.iter().map(|byte| char::from(*byte)), end),
        }
        Some(size + 1)
    }
}
