//! The lexer of the PDF syntax (ISO 32000-1, 7.2 and 7.3).

use crate::error::{CosError, Result};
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
    policy: ParsePolicy,
    max_name_len: usize,
    max_string_len: usize,
}

impl<'a> Lexer<'a> {
    /// Returns a lexer at `pos` that does not limit the length of a name or
    /// a string.
    pub fn new(data: &'a [u8], pos: usize, policy: ParsePolicy) -> Self {
        Lexer {
            data,
            pos,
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
        while let Some(byte) = self.peek() {
            if byte == b'%' {
                while self
                    .peek()
                    .is_some_and(|byte| !matches!(byte, b'\r' | b'\n'))
                {
                    self.pos += 1;
                }
            } else if is_whitespace(byte) {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    /// Returns the next token, or `None` at the end of the data.
    ///
    /// # Errors
    ///
    /// [`CosError::Malformed`] for a string without an end. With
    /// [`ParsePolicy::Strict`], also for each other damaged token.
    pub fn next_token(&mut self) -> Result<Option<Token<'a>>> {
        self.skip_space();
        self.token()
    }

    pub(crate) fn token(&mut self) -> Result<Option<Token<'a>>> {
        let start = self.pos;
        let Some(byte) = self.bump() else {
            return Ok(None);
        };
        Ok(Some(match byte {
            b'/' => Token::Name(self.name()?),
            b'(' => Token::String(self.literal_string(start)?),
            b'<' if self.eat(b'<') => Token::DictOpen,
            b'<' => Token::String(self.hex_string(start)?),
            b'>' if self.eat(b'>') => Token::DictClose,
            b'[' => Token::ArrayOpen,
            b']' => Token::ArrayClose,
            _ if is_number_start(byte) => match self.policy {
                ParsePolicy::Strict => self.strict_number(start)?,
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
        while self.peek().is_some_and(is_regular) {
            if self.pos - start == max {
                return Err(malformed(start, "a token is too long"));
            }
            self.pos += 1;
        }
        Ok(self.since(start))
    }

    fn strict_number(&mut self, start: usize) -> Result<Token<'a>> {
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
            Token::Real(value) if !value.is_finite() => {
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
        while let Some(byte) = self.peek().filter(|&byte| is_regular(byte)) {
            self.pos += 1;
            let digit = |place: usize| self.data.get(self.pos + place).copied().and_then(hex_digit);
            let value = match (byte, digit(0), digit(1)) {
                (b'#', Some(high), Some(low)) => {
                    self.pos += 2;
                    high << 4 | low
                }
                _ => byte,
            };
            if bytes.len() == self.max_name_len {
                return Err(CosError::Limit(Limit::NameLen));
            }
            bytes.push(value);
        }
        Ok(Name::new(bytes))
    }

    fn push(&self, bytes: &mut Vec<u8>, byte: u8) -> Result<()> {
        if bytes.len() == self.max_string_len {
            return Err(CosError::Limit(Limit::StringLen));
        }
        bytes.push(byte);
        Ok(())
    }

    fn literal_string(&mut self, start: usize) -> Result<PdfString> {
        let mut bytes = Vec::new();
        let mut depth = 1usize;
        while let Some(byte) = self.bump() {
            let value = match byte {
                b'\\' if self.peek().is_none() => {
                    return Err(malformed(start, "a literal string ends in a backslash"));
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
                b'\r' => {
                    self.eat(b'\n');
                    b'\n'
                }
                _ => byte,
            };
            self.push(&mut bytes, value)?;
        }
        Err(malformed(
            start,
            "a literal string has no closing parenthesis",
        ))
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
                if let Some(first) = high {
                    self.push(&mut bytes, first << 4)?;
                }
                return Ok(PdfString::hex(bytes));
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
                Some(first) => self.push(&mut bytes, first << 4 | digit)?,
                None => high = Some(digit),
            }
        }
        Err(malformed(
            start,
            "a hexadecimal string has no closing bracket",
        ))
    }
}

fn malformed(at: usize, reason: &'static str) -> CosError {
    CosError::malformed(at as u64, reason)
}
