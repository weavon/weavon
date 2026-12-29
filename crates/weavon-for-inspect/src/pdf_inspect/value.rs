//! The values of a PDF file and the reader for them.

use crate::error::Budget;

const MAX_NESTING: usize = 64;

#[derive(Debug, Clone, PartialEq)]
pub(super) enum Value {
    Null,
    Bool(bool),
    Number(f64),
    Name(String),
    Text(Vec<u8>),
    Array(Vec<Value>),
    Dict(Dict),
    Ref(u32),
    /// An operator of a content stream, or a keyword.
    Word(String),
}

impl Value {
    pub(super) fn number(&self) -> Option<f64> {
        match self {
            Self::Number(number) => Some(*number),
            _ => None,
        }
    }

    pub(super) fn integer(&self) -> Option<i64> {
        self.number()
            .filter(|n| n.fract() == 0.0 && *n >= i64::MIN as f64 && *n < -(i64::MIN as f64))
            .map(|number| number as i64)
    }

    pub(super) fn size(&self) -> Option<usize> {
        usize::try_from(self.integer()?).ok()
    }

    pub(super) fn name(&self) -> Option<&str> {
        match self {
            Self::Name(name) => Some(name),
            _ => None,
        }
    }

    pub(super) fn text(&self) -> Option<&[u8]> {
        match self {
            Self::Text(text) => Some(text),
            _ => None,
        }
    }

    pub(super) fn dict(&self) -> Option<&Dict> {
        match self {
            Self::Dict(dict) => Some(dict),
            _ => None,
        }
    }

    pub(super) fn reference(&self) -> Option<u32> {
        match self {
            Self::Ref(number) => Some(*number),
            _ => None,
        }
    }

    pub(super) fn items(&self) -> &[Value] {
        match self {
            Self::Array(items) => items,
            _ => &[],
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub(super) struct Dict(pub(super) Vec<(String, Value)>);

impl Dict {
    /// The value of `key`. A key with the value `null` is absent.
    pub(super) fn get(&self, key: &str) -> Option<&Value> {
        self.0
            .iter()
            .rev()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value)
            .filter(|value| **value != Value::Null)
    }
}

pub(super) struct Lexer<'a, 'b> {
    pub(super) bytes: &'a [u8],
    pub(super) at: usize,
    budget: &'b Budget,
}

pub(super) fn is_space(byte: u8) -> bool {
    matches!(byte, 0 | 9 | 10 | 12 | 13 | 32)
}

fn is_regular(byte: u8) -> bool {
    !is_space(byte) && !b"()<>[]{}/%".contains(&byte)
}

impl<'a, 'b> Lexer<'a, 'b> {
    pub(super) fn new(bytes: &'a [u8], at: usize, budget: &'b Budget) -> Self {
        Self { bytes, at, budget }
    }

    pub(super) fn peek(&self) -> Option<u8> {
        self.bytes.get(self.at).copied()
    }

    fn next(&mut self) -> Option<u8> {
        let byte = self.peek()?;
        self.at += 1;
        Some(byte)
    }

    fn skip_while(&mut self, wanted: impl Fn(u8) -> bool) -> &'a [u8] {
        let start = self.at;
        while self.peek().is_some_and(&wanted) {
            self.at += 1;
        }
        self.bytes.get(start..self.at).unwrap_or_default()
    }

    /// Skips white space and comments.
    pub(super) fn space(&mut self) {
        loop {
            self.skip_while(is_space);
            if self.peek() != Some(b'%') {
                return;
            }
            self.skip_while(|byte| !matches!(byte, b'\r' | b'\n'));
        }
    }

    pub(super) fn eat(&mut self, token: &[u8]) -> bool {
        let rest = self.bytes.get(self.at..).unwrap_or_default();
        let is_found = rest.starts_with(token);
        if is_found {
            self.at += token.len();
        }
        is_found
    }

    pub(super) fn unsigned(&mut self) -> Option<u32> {
        let digits = self.skip_while(|byte| byte.is_ascii_digit());
        std::str::from_utf8(digits).ok()?.parse().ok()
    }

    /// Reads `N G keyword` and returns `N`. The place stays the same when the text is different.
    pub(super) fn numbered(&mut self, keyword: &[u8]) -> Option<u32> {
        let start = self.at;
        let mut read = || {
            let number = self.unsigned()?;
            self.required_space()?;
            self.unsigned()?;
            self.required_space()?;
            let is_found =
                self.eat(keyword) && !self.peek().is_some_and(|byte| byte.is_ascii_alphanumeric());
            is_found.then_some(number)
        };
        let number = read();
        if number.is_none() {
            self.at = start;
        }
        number
    }

    fn required_space(&mut self) -> Option<()> {
        self.peek().filter(|byte| is_space(*byte))?;
        self.space();
        Some(())
    }

    /// Reads one value. `None` means the end, a damaged value, or an empty budget.
    pub(super) fn value(&mut self) -> Option<Value> {
        self.nested(0)
    }

    fn nested(&mut self, depth: usize) -> Option<Value> {
        self.budget.item().ok()?;
        if depth > MAX_NESTING.min(self.budget.depth) {
            return None;
        }
        self.space();
        match self.peek()? {
            b'(' => self.literal().map(Value::Text),
            b'/' => {
                self.at += 1;
                Some(Value::Name(unescape_name(self.skip_while(is_regular))))
            }
            b'[' => {
                self.at += 1;
                let mut items = Vec::new();
                loop {
                    self.space();
                    if self.eat(b"]") {
                        return Some(Value::Array(items));
                    }
                    items.push(self.nested(depth + 1)?);
                }
            }
            b'<' if self.bytes.get(self.at + 1) == Some(&b'<') => {
                self.at += 2;
                self.entries(b">>", depth).map(Value::Dict)
            }
            b'<' => self.hex().map(Value::Text),
            b'0'..=b'9' | b'+' | b'-' | b'.' => self.number_or_reference(),
            _ => match self.skip_while(is_regular) {
                b"" => None,
                b"null" => Some(Value::Null),
                b"true" => Some(Value::Bool(true)),
                b"false" => Some(Value::Bool(false)),
                word => Some(Value::Word(String::from_utf8_lossy(word).into_owned())),
            },
        }
    }

    /// Reads the entries of a dictionary up to `end`.
    pub(super) fn entries(&mut self, end: &[u8], depth: usize) -> Option<Dict> {
        let mut dict = Dict::default();
        loop {
            self.space();
            if self.eat(end) {
                return Some(dict);
            }
            let Value::Name(key) = self.nested(depth + 1)? else {
                return None;
            };
            dict.0.push((key, self.nested(depth + 1)?));
        }
    }

    fn number_or_reference(&mut self) -> Option<Value> {
        if let Some(number) = self.numbered(b"R") {
            return Some(Value::Ref(number));
        }
        parse_number(self.skip_while(is_regular)).map(Value::Number)
    }

    fn literal(&mut self) -> Option<Vec<u8>> {
        self.at += 1;
        let mut out = Vec::new();
        let mut depth = 1usize;
        loop {
            match self.next()? {
                b')' if depth == 1 => return Some(out),
                b'\\' => out.extend(self.escape()?),
                byte => {
                    match byte {
                        b'(' => depth += 1,
                        b')' => depth -= 1,
                        _ => {}
                    }
                    out.push(byte);
                }
            }
        }
    }

    fn escape(&mut self) -> Option<Option<u8>> {
        Some(match self.next()? {
            b'n' => Some(b'\n'),
            b'r' => Some(b'\r'),
            b't' => Some(b'\t'),
            b'b' => Some(8),
            b'f' => Some(12),
            b'\r' => {
                self.eat(b"\n");
                None
            }
            b'\n' => None,
            digit @ b'0'..=b'7' => {
                let mut code = u32::from(digit - b'0');
                for _ in 0..2 {
                    let Some(digit @ b'0'..=b'7') = self.peek() else {
                        break;
                    };
                    code = code * 8 + u32::from(digit - b'0');
                    self.at += 1;
                }
                Some(code as u8)
            }
            other => Some(other),
        })
    }

    fn hex(&mut self) -> Option<Vec<u8>> {
        self.at += 1;
        let digits = self.skip_while(|byte| byte != b'>');
        self.next()?;
        decode_hex(digits)
    }
}

/// Reads a number. Some producers write `--5` or `1.2.3`, and readers accept the leading part.
fn parse_number(text: &[u8]) -> Option<f64> {
    let text = std::str::from_utf8(text).ok()?;
    if !text
        .bytes()
        .all(|c| c.is_ascii_digit() || matches!(c, b'.' | b'+' | b'-'))
    {
        return None;
    }
    let number = text.parse::<f64>().ok()?;
    number.is_finite().then_some(number)
}

pub(super) fn decode_hex(text: &[u8]) -> Option<Vec<u8>> {
    let mut digits = text
        .iter()
        .filter(|byte| !is_space(**byte))
        .map(|byte| char::from(*byte).to_digit(16).map(|digit| digit as u8))
        .collect::<Option<Vec<u8>>>()?;
    if digits.len() % 2 == 1 {
        digits.push(0);
    }
    let (pairs, _) = digits.as_chunks::<2>();
    Some(pairs.iter().map(|[high, low]| high << 4 | low).collect())
}

fn unescape_name(raw: &[u8]) -> String {
    let mut out = Vec::with_capacity(raw.len());
    let mut rest = raw;
    while let Some((first, after)) = rest.split_first() {
        let escaped = after
            .split_first_chunk::<2>()
            .filter(|(digits, _)| *first == b'#' && digits.iter().all(u8::is_ascii_hexdigit))
            .and_then(|(digits, next)| Some((decode_hex(digits)?, next)));
        match escaped {
            Some((byte, next)) => {
                out.extend(byte);
                rest = next;
            }
            None => {
                out.push(*first);
                rest = after;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::Limits;

    fn read(text: &str) -> Option<Value> {
        let budget = Budget::new(Limits::default());
        Lexer::new(text.as_bytes(), 0, &budget).value()
    }

    #[test]
    fn each_type_of_value_reads() -> Result<(), &'static str> {
        let value =
            read("<</A[1 -2.5 .5 -4]/B(a\\(b\\)\\101(c))/C<4a6>/D 7 0 R/E#20F true/G null>>");
        let Some(Value::Dict(dict)) = value else {
            return Err("missing dictionary");
        };
        let numbers: Vec<_> = dict
            .get("A")
            .ok_or("missing array")?
            .items()
            .iter()
            .filter_map(Value::number)
            .collect();
        assert_eq!(numbers, [1.0, -2.5, 0.5, -4.0]);
        assert_eq!(dict.get("B"), Some(&Value::Text(b"a(b)A(c)".to_vec())));
        assert_eq!(dict.get("C"), Some(&Value::Text(b"J`".to_vec())));
        assert_eq!(dict.get("D"), Some(&Value::Ref(7)));
        assert_eq!(dict.get("E F"), Some(&Value::Bool(true)));
        assert_eq!(dict.get("G"), None);
        Ok(())
    }

    #[test]
    fn a_damaged_value_gives_nothing() {
        let deep = "[".repeat(10_000);
        for text in [
            "--4",
            "1oops",
            "(a",
            "<4",
            "<4x>",
            "[1",
            "<</A>>",
            "<<1 2>>",
            "",
            deep.as_str(),
        ] {
            assert_eq!(read(text), None, "{text}");
        }
    }
}
