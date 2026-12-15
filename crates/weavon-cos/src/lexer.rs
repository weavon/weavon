use weavon_core::byte_source::ByteSource;

use crate::error::CosError;

const FIRST_READ: usize = 512;
const LARGEST_READ: usize = 64 << 10;

pub(crate) struct Cursor<'s> {
    source: &'s dyn ByteSource,
    window: Vec<u8>,
    start: u64,
    pos: usize,
    next_read: usize,
}

impl<'s> Cursor<'s> {
    pub(crate) fn new(source: &'s dyn ByteSource, offset: u64) -> Self {
        Cursor {
            source,
            window: Vec::new(),
            start: offset,
            pos: 0,
            next_read: FIRST_READ,
        }
    }

    pub(crate) fn offset(&self) -> u64 {
        self.start + self.pos as u64
    }

    pub(crate) fn seek(&mut self, offset: u64) {
        match offset.checked_sub(self.start) {
            Some(delta) if delta <= self.window.len() as u64 => self.pos = delta as usize,
            _ => {
                self.start = offset;
                self.window.clear();
                self.pos = 0;
            }
        }
    }

    pub(crate) fn peek(&mut self) -> Result<Option<u8>, CosError> {
        if self.pos >= self.window.len() && !self.fill()? {
            return Ok(None);
        }
        Ok(self.window.get(self.pos).copied())
    }

    pub(crate) fn bump(&mut self) {
        self.pos += 1;
    }

    pub(crate) fn next_byte(&mut self) -> Result<Option<u8>, CosError> {
        let byte = self.peek()?;
        if byte.is_some() {
            self.bump();
        }
        Ok(byte)
    }

    fn fill(&mut self) -> Result<bool, CosError> {
        let offset = self.offset();
        self.start = offset;
        self.window.clear();
        self.pos = 0;
        let rest = self.source.len().saturating_sub(offset);
        if rest == 0 {
            return Ok(false);
        }
        let want = usize::try_from(rest).map_or(self.next_read, |rest| rest.min(self.next_read));
        self.window.resize(want, 0);
        self.source
            .read_exact_at(offset, &mut self.window)
            .map_err(|error| CosError::from(error).at(offset))?;
        self.next_read = (self.next_read * 2).min(LARGEST_READ);
        Ok(true)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Token {
    Int(i64),
    Real(f64),
    Name(Vec<u8>),
    String(Vec<u8>),
    ArrayOpen,
    ArrayClose,
    DictOpen,
    DictClose,
    Keyword(Vec<u8>),
}

impl Token {
    pub(crate) fn is_keyword(&self, keyword: &[u8]) -> bool {
        matches!(self, Token::Keyword(word) if word == keyword)
    }
}

pub(crate) fn is_white(byte: u8) -> bool {
    matches!(byte, 0 | b'\t' | b'\n' | 0x0C | b'\r' | b' ')
}

fn is_delimiter(byte: u8) -> bool {
    matches!(
        byte,
        b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%'
    )
}

fn is_regular(byte: u8) -> bool {
    !is_white(byte) && !is_delimiter(byte)
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// The result of a backslash in a literal string, ISO 32000-1, 7.3.4.2.
enum Escape {
    Byte(u8),
    LineContinuation,
    EndOfSource,
}

pub(crate) struct Lexer<'s> {
    cursor: Cursor<'s>,
    max_token: usize,
}

impl<'s> Lexer<'s> {
    pub(crate) fn new(source: &'s dyn ByteSource, offset: u64, max_token: usize) -> Self {
        Lexer {
            cursor: Cursor::new(source, offset),
            max_token,
        }
    }

    pub(crate) fn offset(&self) -> u64 {
        self.cursor.offset()
    }

    pub(crate) fn seek(&mut self, offset: u64) {
        self.cursor.seek(offset);
    }

    pub(crate) fn cursor(&mut self) -> &mut Cursor<'s> {
        &mut self.cursor
    }

    pub(crate) fn skip_space(&mut self) -> Result<(), CosError> {
        while let Some(byte) = self.cursor.peek()? {
            if is_white(byte) {
                self.cursor.bump();
            } else if byte == b'%' {
                while let Some(byte) = self.cursor.peek()? {
                    if byte == b'\r' || byte == b'\n' {
                        break;
                    }
                    self.cursor.bump();
                }
            } else {
                break;
            }
        }
        Ok(())
    }

    pub(crate) fn next_token(&mut self) -> Result<Option<(u64, Token)>, CosError> {
        self.skip_space()?;
        let offset = self.cursor.offset();
        let Some(byte) = self.cursor.peek()? else {
            return Ok(None);
        };
        let token = match byte {
            b'/' => {
                self.cursor.bump();
                Token::Name(self.name()?)
            }
            b'(' => {
                self.cursor.bump();
                Token::String(self.literal_string()?)
            }
            b'[' => {
                self.cursor.bump();
                Token::ArrayOpen
            }
            b']' => {
                self.cursor.bump();
                Token::ArrayClose
            }
            b'<' => {
                self.cursor.bump();
                if self.cursor.peek()? == Some(b'<') {
                    self.cursor.bump();
                    Token::DictOpen
                } else {
                    Token::String(self.hex_string()?)
                }
            }
            b'>' => {
                self.cursor.bump();
                if self.cursor.next_byte()? != Some(b'>') {
                    return Err(CosError::malformed("a single > is not a token").at(offset));
                }
                Token::DictClose
            }
            byte if is_regular(byte) => self.regular()?,
            _ => {
                return Err(CosError::malformed(format!(
                    "the byte 0x{byte:02X} does not start a token"
                ))
                .at(offset));
            }
        };
        Ok(Some((offset, token)))
    }

    fn push(&self, out: &mut Vec<u8>, byte: u8) -> Result<(), CosError> {
        if out.len() >= self.max_token {
            return Err(CosError::limit(format!(
                "a token is longer than max_token_bytes, {} bytes",
                self.max_token
            ))
            .at(self.cursor.offset()));
        }
        out.push(byte);
        Ok(())
    }

    fn name(&mut self) -> Result<Vec<u8>, CosError> {
        let mut out = Vec::new();
        while let Some(byte) = self.cursor.peek()? {
            if !is_regular(byte) {
                break;
            }
            let at = self.cursor.offset();
            self.cursor.bump();
            let byte = if byte == b'#' {
                let high = self.cursor.next_byte()?.and_then(hex_value);
                let low = self.cursor.next_byte()?.and_then(hex_value);
                match high.zip(low) {
                    Some((high, low)) => high << 4 | low,
                    None => {
                        return Err(CosError::malformed(
                            "a # in a name is not followed by two hexadecimal digits",
                        )
                        .at(at));
                    }
                }
            } else {
                byte
            };
            self.push(&mut out, byte)?;
        }
        Ok(out)
    }

    fn literal_string(&mut self) -> Result<Vec<u8>, CosError> {
        let start = self.cursor.offset();
        let mut out = Vec::new();
        let mut depth = 1usize;
        loop {
            let Some(byte) = self.cursor.next_byte()? else {
                return Err(CosError::malformed("a literal string has no end").at(start));
            };
            let byte = match byte {
                b'(' => {
                    depth += 1;
                    b'('
                }
                b')' => {
                    depth -= 1;
                    if depth == 0 {
                        return Ok(out);
                    }
                    b')'
                }
                b'\\' => match self.escape()? {
                    Escape::Byte(byte) => byte,
                    Escape::LineContinuation | Escape::EndOfSource => continue,
                },
                b'\r' => {
                    if self.cursor.peek()? == Some(b'\n') {
                        self.cursor.bump();
                    }
                    b'\n'
                }
                byte => byte,
            };
            self.push(&mut out, byte)?;
        }
    }

    fn escape(&mut self) -> Result<Escape, CosError> {
        let Some(byte) = self.cursor.next_byte()? else {
            return Ok(Escape::EndOfSource);
        };
        Ok(Escape::Byte(match byte {
            b'n' => b'\n',
            b'r' => b'\r',
            b't' => b'\t',
            b'b' => 0x08,
            b'f' => 0x0C,
            b'0'..=b'7' => {
                let mut value = u32::from(byte - b'0');
                for _ in 0..2 {
                    match self.cursor.peek()? {
                        Some(digit @ b'0'..=b'7') => {
                            self.cursor.bump();
                            value = value * 8 + u32::from(digit - b'0');
                        }
                        _ => break,
                    }
                }
                (value & 0xFF) as u8
            }
            b'\r' => {
                if self.cursor.peek()? == Some(b'\n') {
                    self.cursor.bump();
                }
                return Ok(Escape::LineContinuation);
            }
            b'\n' => return Ok(Escape::LineContinuation),
            other => other,
        }))
    }

    fn hex_string(&mut self) -> Result<Vec<u8>, CosError> {
        let start = self.cursor.offset();
        let mut out = Vec::new();
        let mut high: Option<u8> = None;
        loop {
            let at = self.cursor.offset();
            let Some(byte) = self.cursor.next_byte()? else {
                return Err(CosError::malformed("a hexadecimal string has no end").at(start));
            };
            if byte == b'>' {
                break;
            }
            if is_white(byte) {
                continue;
            }
            let Some(value) = hex_value(byte) else {
                return Err(CosError::malformed(format!(
                    "the byte 0x{byte:02X} is not a hexadecimal digit"
                ))
                .at(at));
            };
            match high.take() {
                Some(first) => self.push(&mut out, first << 4 | value)?,
                None => high = Some(value),
            }
        }
        if let Some(first) = high {
            self.push(&mut out, first << 4)?;
        }
        Ok(out)
    }

    fn regular(&mut self) -> Result<Token, CosError> {
        let start = self.cursor.offset();
        let mut text = Vec::new();
        while let Some(byte) = self.cursor.peek()? {
            if !is_regular(byte) {
                break;
            }
            self.cursor.bump();
            self.push(&mut text, byte)?;
        }
        match text.first() {
            Some(b'0'..=b'9' | b'+' | b'-' | b'.') => {
                number(&text).map_err(|error| error.at(start))
            }
            _ => Ok(Token::Keyword(text)),
        }
    }

    pub(crate) fn stream_data_start(&mut self) -> Result<u64, CosError> {
        while self.cursor.peek()? == Some(b' ') {
            self.cursor.bump();
        }
        match self.cursor.peek()? {
            Some(b'\r') => {
                self.cursor.bump();
                if self.cursor.peek()? == Some(b'\n') {
                    self.cursor.bump();
                }
            }
            Some(b'\n') => self.cursor.bump(),
            _ => {
                return Err(CosError::malformed(
                    "the stream keyword is not followed by an end of line",
                )
                .at(self.cursor.offset()));
            }
        }
        Ok(self.cursor.offset())
    }
}

fn number(text: &[u8]) -> Result<Token, CosError> {
    let digits = text
        .strip_prefix(b"+")
        .or(text.strip_prefix(b"-"))
        .unwrap_or(text);
    let dots = digits.iter().filter(|&&byte| byte == b'.').count();
    let valid = dots <= 1
        && digits.iter().any(u8::is_ascii_digit)
        && digits
            .iter()
            .all(|&byte| byte.is_ascii_digit() || byte == b'.');
    let text = std::str::from_utf8(text).ok().filter(|_| valid);
    let Some(text) = text else {
        return Err(CosError::malformed(
            "a token that starts like a number is not a number",
        ));
    };
    if dots == 0
        && let Ok(value) = text.parse::<i64>()
    {
        return Ok(Token::Int(value));
    }
    match text.parse::<f64>() {
        Ok(value) if value.is_finite() => Ok(Token::Real(value)),
        _ => Err(CosError::malformed("a real number is not finite")),
    }
}
