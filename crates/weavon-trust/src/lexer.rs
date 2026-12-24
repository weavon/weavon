use std::ops::Range;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Token<'a> {
    ArrayStart,
    ArrayEnd,
    DictStart,
    DictEnd,
    /// The text after the slash. [`name_bytes`] reads it.
    Name(&'a [u8]),
    HexString,
    LiteralString,
    Word(&'a [u8]),
}

pub(crate) struct Lexer<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Lexer<'a> {
    pub(crate) fn new(bytes: &'a [u8], at: usize) -> Self {
        Lexer { bytes, at }
    }

    pub(crate) fn at(&self) -> usize {
        self.at
    }

    pub(crate) fn seek(&mut self, at: usize) {
        self.at = at;
    }

    fn peek(&self, ahead: usize) -> Option<u8> {
        self.bytes.get(self.at + ahead).copied()
    }

    pub(crate) fn skip_blank(&mut self) {
        while let Some(byte) = self.peek(0) {
            if byte == b'%' {
                while self
                    .peek(0)
                    .is_some_and(|byte| !matches!(byte, b'\r' | b'\n'))
                {
                    self.at += 1;
                }
            } else if is_whitespace(byte) {
                self.at += 1;
            } else {
                break;
            }
        }
    }

    fn literal_end(&self) -> usize {
        let mut depth = 0usize;
        let mut at = self.at;
        while let Some(byte) = self.bytes.get(at) {
            at += 1;
            match byte {
                b'\\' => at += 1,
                b'(' => depth += 1,
                b')' => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                _ => {}
            }
        }
        at.min(self.bytes.len())
    }

    fn end_while(&self, from: usize, keep: impl Fn(u8) -> bool) -> usize {
        self.bytes
            .get(from..)
            .and_then(|rest| rest.iter().position(|&byte| !keep(byte)))
            .map_or(self.bytes.len(), |len| from + len)
    }
}

impl<'a> Iterator for Lexer<'a> {
    type Item = (Range<usize>, Token<'a>);

    fn next(&mut self) -> Option<Self::Item> {
        self.skip_blank();
        let start = self.at;
        let pair = self.peek(1);
        let (end, token) = match self.peek(0)? {
            b'<' if pair == Some(b'<') => (start + 2, Token::DictStart),
            b'>' if pair == Some(b'>') => (start + 2, Token::DictEnd),
            b'[' => (start + 1, Token::ArrayStart),
            b']' => (start + 1, Token::ArrayEnd),
            b'(' => (self.literal_end(), Token::LiteralString),
            b'<' => {
                let close = self.end_while(start, |byte| byte != b'>');
                ((close + 1).min(self.bytes.len()), Token::HexString)
            }
            b'/' => {
                let end = self.end_while(start + 1, is_regular);
                (end, Token::Name(&self.bytes[start + 1..end]))
            }
            byte if is_regular(byte) => {
                let end = self.end_while(start, is_regular);
                (end, Token::Word(&self.bytes[start..end]))
            }
            _ => (start + 1, Token::Word(&self.bytes[start..start + 1])),
        };
        self.at = end;
        Some((start..end, token))
    }
}

pub(crate) fn is_whitespace(byte: u8) -> bool {
    matches!(byte, b'\0' | b'\t' | b'\n' | 0x0C | b'\r' | b' ')
}

fn is_regular(byte: u8) -> bool {
    !is_whitespace(byte)
        && !matches!(
            byte,
            b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%'
        )
}

pub(crate) fn name_bytes(text: &[u8]) -> Vec<u8> {
    let digit = |at: usize| text.get(at).and_then(|&byte| char::from(byte).to_digit(16));
    let mut out = Vec::with_capacity(text.len());
    let mut at = 0;
    while at < text.len() {
        match (text[at], digit(at + 1), digit(at + 2)) {
            (b'#', Some(high), Some(low)) => {
                out.push((high << 4 | low) as u8);
                at += 3;
            }
            (byte, ..) => {
                out.push(byte);
                at += 1;
            }
        }
    }
    out
}

pub(crate) fn string_bytes(text: &[u8]) -> Vec<u8> {
    match text {
        [b'<', digits @ ..] => hex_bytes(digits),
        [b'(', rest @ ..] => literal_bytes(rest.strip_suffix(b")").unwrap_or(rest)),
        _ => Vec::new(),
    }
}

fn hex_bytes(text: &[u8]) -> Vec<u8> {
    let mut digits: Vec<u8> = text
        .iter()
        .filter_map(|&byte| char::from(byte).to_digit(16))
        .map(|digit| digit as u8)
        .collect();
    if digits.len() % 2 == 1 {
        digits.push(0);
    }
    digits
        .chunks(2)
        .map(|pair| pair[0] << 4 | pair[1])
        .collect()
}

fn literal_bytes(text: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len());
    let mut rest = text;
    while let [first, tail @ ..] = rest {
        rest = tail;
        if *first != b'\\' {
            out.push(*first);
            continue;
        }
        let octal = rest
            .iter()
            .take(3)
            .take_while(|byte| (b'0'..=b'7').contains(byte))
            .count();
        if octal > 0 {
            let value = rest[..octal]
                .iter()
                .fold(0u32, |value, digit| value << 3 | u32::from(digit - b'0'));
            out.push(value as u8);
            rest = &rest[octal..];
            continue;
        }
        match rest {
            [b'\r', b'\n', tail @ ..] | [b'\r' | b'\n', tail @ ..] => rest = tail,
            [escaped, tail @ ..] => {
                out.push(match escaped {
                    b'n' => b'\n',
                    b'r' => b'\r',
                    b't' => b'\t',
                    b'b' => 0x08,
                    b'f' => 0x0C,
                    other => *other,
                });
                rest = tail;
            }
            [] => {}
        }
    }
    out
}

/// Readers can take different values of a key that occurs two times.
pub(crate) fn only_value(bytes: &[u8], offset: usize, key: &[u8]) -> Option<Range<usize>> {
    let mut lexer = Lexer::new(bytes, offset);
    let header = [lexer.next()?, lexer.next()?, lexer.next()?];
    if header[2].1 != Token::Word(b"obj") {
        return None;
    }
    only_entry(&mut lexer, key)
}

pub(crate) fn only_entry(lexer: &mut Lexer<'_>, key: &[u8]) -> Option<Range<usize>> {
    if lexer.next()?.1 != Token::DictStart {
        return None;
    }
    let mut found = None;
    loop {
        let is_key = match lexer.next()?.1 {
            Token::DictEnd => return found,
            Token::Name(name) => name_bytes(name) == key,
            _ => return None,
        };
        let value = value(lexer)?;
        if is_key && found.replace(value).is_some() {
            return None;
        }
    }
}

fn value(lexer: &mut Lexer<'_>) -> Option<Range<usize>> {
    let (first, token) = lexer.next()?;
    let mut end = first.end;
    match token {
        Token::DictStart | Token::ArrayStart => {
            let mut depth = 1;
            while depth > 0 {
                let (place, token) = lexer.next()?;
                match token {
                    Token::DictStart | Token::ArrayStart => depth += 1,
                    Token::DictEnd | Token::ArrayEnd => depth -= 1,
                    _ => {}
                }
                end = place.end;
            }
        }
        Token::Word(_) => {
            let after_number = lexer.at();
            let generation = lexer.next();
            let keyword = lexer.next();
            match (generation, keyword) {
                (Some((_, Token::Word(_))), Some((place, Token::Word(b"R")))) => end = place.end,
                _ => lexer.seek(after_number),
            }
        }
        _ => {}
    }
    Some(first.start..end)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn find<'a>(text: &'a str, key: &str) -> Option<&'a str> {
        only_value(text.as_bytes(), 0, key.as_bytes()).map(|place| &text[place])
    }

    #[test]
    fn the_only_value_of_a_key_has_a_place() {
        let text = "4 0 obj % note\n<</A[1 2 R<<//B 1>>]/B 7 0 R/C(\\)(x))/D 5/#45 <0 1>/F/G>>";
        assert_eq!(find(text, "A"), Some("[1 2 R<<//B 1>>]"));
        assert_eq!(find(text, "B"), Some("7 0 R"));
        assert_eq!(find(text, "C"), Some("(\\)(x))"));
        assert_eq!(find(text, "D"), Some("5"));
        assert_eq!(find(text, "E"), Some("<0 1>"));
        assert_eq!(find(text, "F"), Some("/G"));
        assert_eq!(find(text, "G"), None);
    }

    #[test]
    fn a_key_that_occurs_two_times_has_no_value() {
        assert_eq!(find("4 0 obj<</A 1/B 2/A 3>>", "A"), None);
        assert_eq!(find("4 0 obj<</A 1/B 2/#41 3>>", "A"), None);
        assert_eq!(find("4 0 obj<</A 1/B<</A 3>>>>", "A"), Some("1"));
    }

    #[test]
    fn a_dictionary_with_no_end_has_no_value() {
        let text = "4 0 obj<</A[1(2)<<3>>]/B<4>>>";
        for end in 0..text.len() {
            assert_eq!(find(&text[..end], "A"), None, "{end}");
        }
        assert_eq!(find("4 0 obj 7", "A"), None);
    }

    #[test]
    fn a_string_gives_its_bytes() {
        assert_eq!(string_bytes(b"<4 14>"), b"A@");
        assert_eq!(string_bytes(b"(a\\)\\101\\n\\\r\nb(c))"), b"a)A\nb(c)");
        assert_eq!(string_bytes(b"(a\\"), b"a");
    }
}
