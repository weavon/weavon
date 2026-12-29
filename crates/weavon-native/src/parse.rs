//! Lexes the text of a Haskell value for streaming decoding in `decode.rs`.

use weavon_ast::Text;
use weavon_ast::slicing::SliceExt as _;
use weavon_core::shared::text_from;
use weavon_core::shared::{is_haskell_alpha, is_haskell_alphanum};

/// The input is not a value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ParseError;

pub(crate) type Parsed<T> = Result<T, ParseError>;

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Token {
    Open,
    Close,
    OpenBracket,
    CloseBracket,
    OpenBrace,
    CloseBrace,
    Comma,
    Equals,
    Minus,
    Ident(Text),
    Str(Text),
    Char(char),
    Num(Text),
}

/// Returns `true` for the characters that the Haskell function `isSpace` accepts.
fn is_haskell_space(c: char) -> bool {
    matches!(c, ' ' | '\t'..='\r' | '\u{a0}' | '\u{1680}' | '\u{2000}'..='\u{200a}')
        || matches!(c, '\u{202f}' | '\u{205f}' | '\u{3000}')
}

fn is_symbol(c: char) -> bool {
    matches!(
        c,
        '!' | '#'
            | '$'
            | '%'
            | '&'
            | '*'
            | '+'
            | '.'
            | '/'
            | '<'
            | '='
            | '>'
            | '?'
            | '@'
            | '\\'
            | '^'
            | '|'
            | '-'
            | '~'
            | ':'
    )
}

fn is_ident_char(c: char) -> bool {
    is_haskell_alphanum(c) || c == '_' || c == '\''
}

/// The names of the ASCII control characters 0..=32 in order, followed by DEL (127).
const ASCII_ESCAPES: &str = "NUL SOH STX ETX EOT ENQ ACK BEL BS HT LF VT FF CR SO SI DLE DC1 DC2 DC3 DC4 NAK SYN ETB CAN EM SUB ESC FS GS RS US SP DEL";

#[derive(Clone, Copy)]
pub(crate) struct Lexer<'a> {
    pub(crate) rest: &'a str,
}

impl<'a> Lexer<'a> {
    pub(crate) fn new(rest: &'a str) -> Self {
        Self { rest }
    }

    fn split(&mut self, end: usize) -> &'a str {
        let (taken, rest) = self.rest.split_at(end);
        self.rest = rest;
        taken
    }

    #[inline(never)]
    fn take_while(&mut self, keep: fn(char) -> bool) -> &'a str {
        let end = self
            .rest
            .char_indices()
            .find(|&(_, c)| !keep(c))
            .map_or(self.rest.len(), |(index, _)| index);
        self.split(end)
    }

    fn next_char(&mut self) -> Option<char> {
        let mut chars = self.rest.chars();
        let c = chars.next()?;
        self.rest = chars.as_str();
        Some(c)
    }

    pub(crate) fn token(&mut self) -> Parsed<Option<Token>> {
        self.take_while(is_haskell_space);
        let Some(c) = self.rest.chars().next() else {
            return Ok(None);
        };
        Ok(Some(match c {
            '(' | ')' | '[' | ']' | '{' | '}' | ',' => {
                self.next_char();
                match c {
                    '(' => Token::Open,
                    ')' => Token::Close,
                    '[' => Token::OpenBracket,
                    ']' => Token::CloseBracket,
                    '{' => Token::OpenBrace,
                    '}' => Token::CloseBrace,
                    _ => Token::Comma,
                }
            }
            '\'' => {
                self.next_char();
                let c = match self.next_char().ok_or(ParseError)? {
                    '\\' => self.escape()?.ok_or(ParseError)?,
                    '\'' => return Err(ParseError),
                    c => c,
                };
                if self.next_char() != Some('\'') {
                    return Err(ParseError);
                }
                Token::Char(c)
            }
            '"' => {
                self.next_char();
                Token::Str(self.string()?)
            }
            '0'..='9' => Token::Num(self.number()),
            _ if is_symbol(c) => match self.take_while(is_symbol) {
                "-" => Token::Minus,
                "=" => Token::Equals,
                _ => return Err(ParseError),
            },
            _ if is_haskell_alpha(c) || c == '_' => {
                Token::Ident(text_from(self.take_while(is_ident_char)))
            }
            _ => return Err(ParseError),
        }))
    }

    fn number(&mut self) -> Text {
        let rest = self.rest;
        let bytes = rest.as_bytes();
        let radix_digits = |prefix: u8, keep: fn(&u8) -> bool| {
            (bytes.first() == Some(&b'0')
                && bytes.get(1).map(u8::to_ascii_lowercase) == Some(prefix)
                && bytes.get(2).is_some_and(keep))
            .then(|| 2 + bytes.at(2..).iter().take_while(|b| keep(b)).count())
        };
        let end = radix_digits(b'x', u8::is_ascii_hexdigit)
            .or_else(|| radix_digits(b'o', |b| (b'0'..=b'7').contains(b)))
            .unwrap_or_else(|| {
                let digits = |from: usize| {
                    bytes[from..]
                        .iter()
                        .take_while(|b| b.is_ascii_digit())
                        .count()
                };
                let mut end = digits(0);
                if bytes.get(end) == Some(&b'.')
                    && bytes.get(end + 1).is_some_and(u8::is_ascii_digit)
                {
                    end += 1 + digits(end + 1);
                }
                if matches!(bytes.get(end), Some(b'e' | b'E')) {
                    let sign = usize::from(matches!(bytes.get(end + 1), Some(b'+' | b'-')));
                    if bytes.get(end + 1 + sign).is_some_and(u8::is_ascii_digit) {
                        end += 1 + sign + digits(end + 1 + sign);
                    }
                }
                end
            });
        text_from(self.split(end))
    }

    /// Reads a string literal after its opening quote.
    fn string(&mut self) -> Parsed<Text> {
        let mut out = Text::default();
        loop {
            let end = self.rest.bytes().position(|b| matches!(b, b'"' | b'\\'));
            out.push_str(self.split(end.ok_or(ParseError)?));
            if self.next_char() == Some('"') {
                return Ok(out);
            }
            if let Some(c) = self.escape()? {
                out.push(c);
            }
        }
    }

    /// Reads an escape after its backslash. `None` is the empty escape `\&` or a gap.
    fn escape(&mut self) -> Parsed<Option<char>> {
        let c = self.next_char().ok_or(ParseError)?;
        let simple = match c {
            'a' => Some('\u{7}'),
            'b' => Some('\u{8}'),
            'f' => Some('\u{c}'),
            'n' => Some('\n'),
            'r' => Some('\r'),
            't' => Some('\t'),
            'v' => Some('\u{b}'),
            '\\' | '"' | '\'' => Some(c),
            _ => None,
        };
        if simple.is_some() {
            return Ok(simple);
        }
        let code = match c {
            '&' => return Ok(None),
            _ if is_haskell_space(c) => {
                self.take_while(is_haskell_space);
                return match self.next_char() {
                    Some('\\') => Ok(None),
                    _ => Err(ParseError),
                };
            }
            '^' => match self.next_char() {
                Some(control @ '@'..='_') => control as u32 - 64,
                _ => return Err(ParseError),
            },
            '0'..='9' => {
                let tail = self.take_while(|d| d.is_ascii_digit());
                code_point(Some(c), tail, 10)?
            }
            'x' | 'X' => code_point(None, self.take_while(|d| d.is_ascii_hexdigit()), 16)?,
            'o' | 'O' => code_point(None, self.take_while(|d| ('0'..='7').contains(&d)), 8)?,
            _ => {
                let mut best: Option<(&str, u32)> = None;
                for (index, name) in ASCII_ESCAPES.split(' ').enumerate() {
                    let Some(tail) = name.strip_prefix(c) else {
                        continue;
                    };
                    if self.rest.starts_with(tail) && best.is_none_or(|(b, _)| tail.len() > b.len())
                    {
                        let code = if index == 33 { 127 } else { index as u32 };
                        best = Some((tail, code));
                    }
                }
                let (tail, code) = best.ok_or(ParseError)?;
                self.rest = self.rest.get(tail.len()..).ok_or(ParseError)?;
                code
            }
        };
        // Data.Text replaces a surrogate code point with U+FFFD.
        Ok(Some(char::from_u32(code).unwrap_or('\u{fffd}')))
    }
}

fn code_point(first: Option<char>, digits: &str, radix: u32) -> Parsed<u32> {
    if first.is_none() && digits.is_empty() {
        return Err(ParseError);
    }
    let mut value: u32 = 0;
    for digit in first.into_iter().chain(digits.chars()) {
        let digit = digit.to_digit(radix).ok_or(ParseError)?;
        value = value
            .checked_mul(radix)
            .and_then(|v| v.checked_add(digit))
            .filter(|v| *v <= 0x10ffff)
            .ok_or(ParseError)?;
    }
    Ok(value)
}
