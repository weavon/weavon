//! The lexer of the PDF syntax (ISO 32000-1, 7.2 and 7.3).

use std::ops::Range;

#[cfg(doc)]
use crate::error::CosError;
use crate::error::{CosResult, Fault, Result};
use crate::limits::Limit;
use crate::object::{Name, PdfString};
use crate::serialize::MAX_NUMBER_LEN;

const MAX_KEYWORD_LEN: usize = 32;

/// How a read treats bytes that break the PDF syntax.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ParsePolicy {
    /// The first damaged token is an error, so that a write never builds on
    /// a guess.
    #[default]
    Strict,
    /// A damaged token gives the value that common viewers show. Only a
    /// string without an end is an error.
    Repair,
}

impl ParsePolicy {
    pub(crate) fn generation(self, value: impl TryInto<u16>) -> Option<u16> {
        match (value.try_into(), self) {
            (Ok(value), _) => Some(value),
            (Err(_), ParsePolicy::Repair) => Some(u16::MAX),
            (Err(_), ParsePolicy::Strict) => None,
        }
    }
}

/// What a [`Lexer`] does at a string without an end.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OpenString {
    /// The string is an error.
    #[default]
    Refuse,
    /// The string has the bytes to the end of the data.
    ToEnd,
    /// A literal string is empty, and the lexer goes on at the byte after
    /// its `(`. Each such string costs a read to the end of the data, so
    /// the lexer does this only the given number of times. After that, `(`
    /// is a delimiter that starts no token. A hexadecimal string has the
    /// bytes to the end of the data.
    GoOn(u8),
}

/// One token of the PDF syntax.
#[derive(Debug, Clone, PartialEq)]
pub enum Token<'a> {
    /// A number without a point that fits in 64 bits.
    Int(i64),
    /// Each other number.
    Real(f64),
    /// A name, without the slash and the `#XX` escapes.
    Name(Name),
    /// A literal string or a hexadecimal string.
    String(PdfString),
    /// `[`
    ArrayOpen,
    /// `]`
    ArrayClose,
    /// `<<`
    DictOpen,
    /// `>>`
    DictClose,
    /// A bare word, such as `obj`, `R`, `true` or a content operator. With
    /// [`ParsePolicy::Repair`], also a delimiter that starts no token.
    Keyword(&'a [u8]),
}

/// Returns `true` for a white-space byte (ISO 32000-1, Table 1).
pub fn is_whitespace(byte: u8) -> bool {
    matches!(byte, b'\0' | b'\t' | b'\n' | 0x0c | b'\r' | b' ')
}

/// Returns `true` for a delimiter byte (ISO 32000-1, Table 2).
pub fn is_delimiter(byte: u8) -> bool {
    matches!(
        byte,
        b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%'
    )
}

pub(crate) fn named<T: Copy>(name: &[u8], names: &[(&[u8], T)]) -> Option<T> {
    names
        .iter()
        .find_map(|&(word, value)| (name == word).then_some(value))
}

pub(crate) fn is_regular(byte: u8) -> bool {
    !is_whitespace(byte) && !is_delimiter(byte)
}

pub(crate) fn is_number_start(byte: u8) -> bool {
    matches!(byte, b'+' | b'-' | b'.' | b'0'..=b'9')
}

/// Returns `true` when `bytes` is a word of `words`, a list with one space
/// between two words.
pub(crate) fn is_one_of(bytes: &[u8], words: &str) -> bool {
    words.split(' ').any(|word| word.as_bytes() == bytes)
}

pub(crate) fn hex_digit(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// Reads tokens from `data`. The offset of an error counts from the start of
/// `data`.
#[derive(Debug, Clone)]
pub struct Lexer<'a> {
    /// The bytes to read.
    pub data: &'a [u8],
    /// The place of the next byte.
    pub pos: usize,
    /// What the lexer does at a string without an end.
    pub open_string: OpenString,
    /// Keeps the bytes of a line end in a literal string. The lexer else gives
    /// one line feed (ISO 32000-1, 7.3.4.2), and not each viewer does so.
    pub keep_line_ends: bool,
    policy: ParsePolicy,
    max_name_len: usize,
    max_string_len: usize,
}

impl<'a> Lexer<'a> {
    /// Returns a lexer at `pos` that does not limit the length of a name or
    /// a string.
    #[inline(never)]
    pub fn new(data: &'a [u8], pos: usize, policy: ParsePolicy) -> Self {
        Lexer {
            data,
            pos,
            open_string: OpenString::Refuse,
            keep_line_ends: false,
            policy,
            max_name_len: usize::MAX,
            max_string_len: usize::MAX,
        }
    }

    pub(crate) fn with_max_lens(mut self, name: usize, string: usize) -> Self {
        self.max_name_len = name;
        self.max_string_len = string;
        self
    }

    fn peek(&self) -> Option<u8> {
        self.data.get(self.pos).copied()
    }

    fn bump(&mut self) -> Option<u8> {
        let byte = self.peek();
        self.pos += usize::from(byte.is_some());
        byte
    }

    fn eat(&mut self, byte: u8) -> bool {
        let found = self.peek() == Some(byte);
        self.pos += usize::from(found);
        found
    }

    /// Skips white space and comments.
    pub fn skip_space(&mut self) {
        while self.next_comment().is_some() {}
    }

    /// Skips white space and the comment after it. Returns the bytes after
    /// the `%`, or `None` when no comment comes next.
    pub fn next_comment(&mut self) -> Option<&'a [u8]> {
        self.take_while(usize::MAX, is_whitespace);
        if !self.eat(b'%') {
            return None;
        }
        Some(self.take_while(usize::MAX, |byte| !matches!(byte, b'\r' | b'\n')))
    }

    /// Reads the bytes up to the next white space or delimiter. The result
    /// can be empty.
    pub fn word(&mut self) -> &'a [u8] {
        self.take_while(usize::MAX, is_regular)
    }

    fn take_while(&mut self, max: usize, test: impl Fn(u8) -> bool) -> &'a [u8] {
        let rest = self.data.get(self.pos..).unwrap_or_default();
        let rest = rest.get(..max).unwrap_or(rest);
        let len = rest.iter().position(|&byte| !test(byte));
        let run = rest.get(..len.unwrap_or(rest.len())).unwrap_or_default();
        self.pos += run.len();
        run
    }

    /// Returns the next token, or `None` at the end of the data.
    ///
    /// # Errors
    ///
    /// [`CosError::Malformed`] for a string without an end, unless
    /// [`Lexer::open_string`] permits it. With [`ParsePolicy::Strict`], also
    /// for each other damaged token.
    pub fn next_token(&mut self) -> CosResult<Option<Token<'a>>> {
        Ok(self.read_token()?)
    }

    pub(crate) fn read_token(&mut self) -> Result<Option<Token<'a>>> {
        self.skip_space();
        self.token()
    }

    /// Reads a token and its byte range in the input, excluding leading
    /// white space and comments. For a name, the range includes the slash
    /// and the original escapes. Set [`pos`](Self::pos) to seek.
    ///
    /// # Errors
    ///
    /// The errors of [`Self::next_token`].
    pub fn next_spanned(&mut self) -> CosResult<Option<(Range<usize>, Token<'a>)>> {
        self.skip_space();
        let start = self.pos;
        Ok(self.token()?.map(|token| (start..self.pos, token)))
    }

    /// Scans the next token without decoding or allocating. Returns its
    /// range and the corresponding input bytes, including any delimiters.
    ///
    /// This scan skips comments and white space. It keeps each bare word
    /// whole, even when it starts with digits. It reads an unclosed string
    /// to the end of the input and a stray delimiter as one byte, regardless
    /// of the parse policy. Use [`Self::next_spanned`] to validate tokens.
    pub fn next_raw(&mut self) -> Option<(Range<usize>, &'a [u8])> {
        self.skip_space();
        let start = self.pos;
        match self.bump()? {
            b'<' if self.eat(b'<') => {}
            b'<' => while self.bump().is_some_and(|byte| byte != b'>') {},
            b'>' => {
                self.eat(b'>');
            }
            b'(' => {
                let mut depth = 1usize;
                while let Some(byte) = self.bump() {
                    match byte {
                        b'\\' => {
                            self.bump();
                        }
                        b'(' => depth += 1,
                        b')' if depth == 1 => break,
                        b')' => depth -= 1,
                        _ => {}
                    }
                }
            }
            byte if byte == b'/' || is_regular(byte) => {
                self.word();
            }
            _ => {}
        }
        Some((start..self.pos, self.since(start)))
    }

    pub(crate) fn token(&mut self) -> Result<Option<Token<'a>>> {
        self.value_token::<false>()
    }

    pub(crate) fn value_token<const RAW: bool>(&mut self) -> Result<Option<Token<'a>>> {
        let start = self.pos;
        let Some(byte) = self.bump() else {
            return Ok(None);
        };
        Ok(Some(match byte {
            b'/' => Token::Name(self.name()?),
            b'(' if self.open_string != OpenString::GoOn(0) => {
                Token::String(self.literal_string(start)?)
            }
            b'<' if self.eat(b'<') => Token::DictOpen,
            b'<' => Token::String(self.hex_string(start)?),
            b'>' if self.eat(b'>') => Token::DictClose,
            b'[' => Token::ArrayOpen,
            b']' => Token::ArrayClose,
            _ if is_number_start(byte) => match self.policy {
                ParsePolicy::Strict => self.strict_number::<RAW>(start)?,
                ParsePolicy::Repair if RAW => {
                    let word = self.regular_run(start, MAX_NUMBER_LEN)?;
                    if !word.iter().any(u8::is_ascii_digit) {
                        return Err(malformed(start, "a number has no digits"));
                    }
                    let text = std::str::from_utf8(word).unwrap_or_default();
                    if let Ok(value) = text.parse() {
                        Token::Int(value)
                    } else {
                        let value = text
                            .parse()
                            .map_err(|_| malformed(start, "invalid number"))?;
                        Token::Real(value)
                    }
                }
                ParsePolicy::Repair => match self.number_prefix(start) {
                    Token::Real(value) if !value.is_finite() => Token::Real(0.0),
                    number => number,
                },
            },
            _ if is_regular(byte) => {
                let max = match self.policy {
                    ParsePolicy::Strict => MAX_KEYWORD_LEN,
                    ParsePolicy::Repair => usize::MAX,
                };
                Token::Keyword(self.regular_run(start, max)?)
            }
            _ => match self.policy {
                ParsePolicy::Strict => {
                    return Err(malformed(start, "a delimiter that starts no token"));
                }
                ParsePolicy::Repair => Token::Keyword(self.since(start)),
            },
        }))
    }

    pub(crate) fn operator(&mut self) -> Result<&'a [u8]> {
        let start = self.pos;
        if !self.bump().is_some_and(is_regular) {
            return Err(malformed(start, "a content stream has no operator here"));
        }
        self.regular_run(start, MAX_KEYWORD_LEN)
    }

    fn since(&self, start: usize) -> &'a [u8] {
        self.data.get(start..self.pos).unwrap_or_default()
    }

    fn regular_run(&mut self, start: usize, max: usize) -> Result<&'a [u8]> {
        let room = max - (self.pos - start);
        self.take_while(room, is_regular);
        if self.pos - start == max && self.peek().is_some_and(is_regular) {
            return Err(malformed(start, "a token is too long"));
        }
        Ok(self.since(start))
    }

    fn strict_number<const RAW: bool>(&mut self, start: usize) -> Result<Token<'a>> {
        let run = self.regular_run(start, MAX_NUMBER_LEN)?;
        self.pos = start;
        let number = self.number_prefix(start);
        if self.since(start) != run || !run.iter().any(u8::is_ascii_digit) {
            self.pos = start + run.len();
            return Err(malformed(
                start,
                "a number has bytes other than a sign, digits and one point",
            ));
        }
        match number {
            Token::Real(value) if !RAW && !value.is_finite() => {
                Err(malformed(start, "a number is out of range"))
            }
            number => Ok(number),
        }
    }

    fn number_prefix(&mut self, start: usize) -> Token<'a> {
        self.pos = start;
        if matches!(self.peek(), Some(b'+' | b'-')) {
            self.pos += 1;
        }
        let mut real = false;
        while let Some(byte) = self.peek() {
            match byte {
                b'0'..=b'9' => {}
                b'.' if !real => real = true,
                _ => break,
            }
            self.pos += 1;
        }
        let text = std::str::from_utf8(self.since(start)).unwrap_or_default();
        if !real {
            if let Ok(value) = text.parse() {
                return Token::Int(value);
            }
            if !text.bytes().any(|byte| byte.is_ascii_digit()) {
                return Token::Int(0);
            }
        }
        Token::Real(text.parse().unwrap_or(0.0))
    }

    fn name(&mut self) -> Result<Name> {
        let mut bytes = Vec::new();
        loop {
            self.push_while(&mut bytes, Limit::NameLen, |byte| {
                byte != b'#' && is_regular(byte)
            })?;
            if !self.eat(b'#') {
                return Ok(Name::new(bytes));
            }
            let digit = |place: usize| self.data.get(self.pos + place).copied().and_then(hex_digit);
            let value = match (digit(0), digit(1)) {
                (Some(high), Some(low)) => {
                    self.pos += 2;
                    high << 4 | low
                }
                _ => b'#',
            };
            self.push(&mut bytes, value, Limit::NameLen)?;
        }
    }

    fn room(&self, bytes: &[u8], limit: Limit) -> usize {
        let max = match limit {
            Limit::NameLen => self.max_name_len,
            _ => self.max_string_len,
        };
        max - bytes.len()
    }

    fn push(&self, bytes: &mut Vec<u8>, byte: u8, limit: Limit) -> Result<()> {
        if self.room(bytes, limit) == 0 {
            return Err(Fault::limit(limit));
        }
        bytes.push(byte);
        Ok(())
    }

    fn push_while(
        &mut self,
        bytes: &mut Vec<u8>,
        limit: Limit,
        test: impl Fn(u8) -> bool,
    ) -> Result<()> {
        let room = self.room(bytes, limit);
        let run = self.take_while(room.saturating_add(1), test);
        if run.len() > room {
            return Err(Fault::limit(limit));
        }
        bytes.extend_from_slice(run);
        Ok(())
    }

    fn literal_string(&mut self, start: usize) -> Result<PdfString> {
        let mut bytes = Vec::new();
        let mut depth = 1usize;
        let mut reason = "a literal string has no closing parenthesis";
        loop {
            self.push_while(&mut bytes, Limit::StringLen, |byte| {
                !matches!(byte, b'\\' | b'(' | b')' | b'\r')
            })?;
            let Some(byte) = self.bump() else { break };
            let value = match byte {
                b'\\' if self.peek().is_none() => {
                    reason = "a literal string ends in a backslash";
                    break;
                }
                b'\\' => match self.escape() {
                    Some(value) => value,
                    None => continue,
                },
                b'(' => {
                    depth += 1;
                    byte
                }
                b')' => {
                    depth -= 1;
                    if depth == 0 {
                        return Ok(PdfString::literal(bytes));
                    }
                    byte
                }
                b'\r' if !self.keep_line_ends => {
                    self.eat(b'\n');
                    b'\n'
                }
                _ => byte,
            };
            self.push(&mut bytes, value, Limit::StringLen)?;
        }
        match self.open_string {
            OpenString::Refuse => return Err(malformed(start, reason)),
            OpenString::ToEnd => {}
            OpenString::GoOn(left) => {
                self.open_string = OpenString::GoOn(left.saturating_sub(1));
                self.pos = start + 1;
                bytes.clear();
            }
        }
        Ok(PdfString::literal(bytes))
    }

    /// A backslash at the end of a line gives no byte.
    fn escape(&mut self) -> Option<u8> {
        Some(match self.bump()? {
            b'n' => b'\n',
            b'r' => b'\r',
            b't' => b'\t',
            b'b' => 0x08,
            b'f' => 0x0c,
            byte @ b'0'..=b'7' => {
                let mut value = u32::from(byte - b'0');
                for _ in 0..2 {
                    let Some(digit @ b'0'..=b'7') = self.peek() else {
                        break;
                    };
                    value = value * 8 + u32::from(digit - b'0');
                    self.pos += 1;
                }
                (value & 0xff) as u8
            }
            b'\r' => {
                self.eat(b'\n');
                return None;
            }
            b'\n' => return None,
            byte => byte,
        })
    }

    fn hex_string(&mut self, start: usize) -> Result<PdfString> {
        let mut bytes = Vec::new();
        let mut high: Option<u8> = None;
        while let Some(byte) = self.bump() {
            if byte == b'>' {
                return self.end_hex(bytes, high);
            }
            let Some(digit) = hex_digit(byte) else {
                if is_whitespace(byte) || self.policy == ParsePolicy::Repair {
                    continue;
                }
                return Err(malformed(
                    start,
                    "a hexadecimal string has a byte that is not a hex digit",
                ));
            };
            match high.take() {
                Some(first) => self.push(&mut bytes, first << 4 | digit, Limit::StringLen)?,
                None => high = Some(digit),
            }
        }
        if self.open_string == OpenString::Refuse {
            return Err(malformed(
                start,
                "a hexadecimal string has no closing bracket",
            ));
        }
        self.end_hex(bytes, high)
    }

    fn end_hex(&self, mut bytes: Vec<u8>, high: Option<u8>) -> Result<PdfString> {
        if let Some(first) = high {
            self.push(&mut bytes, first << 4, Limit::StringLen)?;
        }
        Ok(PdfString::hex(bytes))
    }
}

fn malformed(at: usize, reason: &'static str) -> Fault {
    Fault::malformed(at as u64, reason)
}
