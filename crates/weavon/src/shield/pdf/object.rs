//! The objects of a PDF file (ISO 32000-1, clause 7.3). A dictionary keeps
//! each copy of a repeated key, because each copy can hide text.

use weavon_cos::{
    OpenString, ParsePolicy, PdfString, Token as CosToken, is_delimiter, is_whitespace,
};

#[derive(Debug, Clone, PartialEq)]
pub(super) enum Object {
    Null,
    Bool(bool),
    Number(f64),
    Name(String),
    String(Vec<u8>),
    Array(Vec<Object>),
    Dict(Dict),
    Ref(u32),
    Stream(Dict, usize, usize),
}

pub(super) type Dict = Vec<(String, Object)>;

impl Object {
    pub(super) fn dict(&self) -> Option<&Dict> {
        match self {
            Object::Dict(dict) | Object::Stream(dict, _, _) => Some(dict),
            _ => None,
        }
    }

    pub(super) fn name(&self) -> Option<&str> {
        match self {
            Object::Name(name) => Some(name),
            _ => None,
        }
    }

    pub(super) fn number(&self) -> Option<f64> {
        match self {
            Object::Number(value) => Some(*value),
            _ => None,
        }
    }

    pub(super) fn array(&self) -> Option<&[Object]> {
        match self {
            Object::Array(items) => Some(items),
            _ => None,
        }
    }
}

pub(super) fn get<'d>(dict: &'d Dict, key: &str) -> Option<&'d Object> {
    dict.iter()
        .rev()
        .find(|(name, _)| name == key)
        .map(|(_, value)| value)
}

#[derive(Debug, Clone, PartialEq)]
pub(super) enum Token<'a> {
    Object(Object),
    Keyword(&'a str),
}

/// The most collection items and comments that a new lexer keeps.
pub(super) const MAX_ITEMS: usize = 1 << 19;

/// A lexer reads this many strings without an end again, from the byte after
/// their `(`.
pub(super) const REREAD_UNCLOSED: OpenString = OpenString::GoOn(8);

/// A comment and the offset of its first byte after `%`.
pub(super) type Comment<'a> = (usize, &'a [u8]);

pub(super) struct Lexer<'a> {
    pub(super) tokens: weavon_cos::Lexer<'a>,
    pub(super) max_depth: usize,
    pub(super) comments: Vec<Comment<'a>>,
    /// Tells if an array or a dictionary nests deeper than `max_depth`, so
    /// the lexer read it as `null`.
    pub(super) too_deep: bool,
    /// The offset after the words that [`Lexer::object`] read past a number or
    /// a dictionary. A reference or a stream does not set it.
    pub(super) reached: usize,
    pub(super) items_left: usize,
    pub(super) full: bool,
}

impl<'a> Lexer<'a> {
    #[inline(never)]
    pub(super) fn new(bytes: &'a [u8], at: usize, max_depth: usize) -> Self {
        let mut tokens = weavon_cos::Lexer::new(bytes, at, ParsePolicy::Repair);
        tokens.open_string = OpenString::ToEnd;
        tokens.keep_line_ends = true;
        Lexer {
            tokens,
            max_depth,
            comments: Vec::new(),
            too_deep: false,
            reached: at,
            items_left: MAX_ITEMS,
            full: false,
        }
    }

    fn take_item(&mut self) -> bool {
        let left = self.items_left.checked_sub(1);
        self.full |= left.is_none();
        self.items_left = left.unwrap_or(0);
        left.is_some()
    }

    fn peek(&self) -> Option<u8> {
        self.tokens.data.get(self.tokens.pos).copied()
    }

    pub(super) fn skip_white(&mut self) {
        while let Some(comment) = self.tokens.next_comment() {
            if self.take_item() {
                self.comments
                    .push((self.tokens.pos - comment.len(), comment));
            }
        }
    }

    /// Reads to the end and keeps only the comments.
    pub(super) fn skip_to_end(&mut self) {
        loop {
            self.skip_white();
            match self.peek() {
                None => break,
                Some(b'(') => drop(self.tokens.next_token()),
                Some(_) => self.tokens.pos += 1,
            }
        }
    }

    pub(super) fn token(&mut self) -> Option<Token<'a>> {
        self.token_at(0)
    }

    fn token_at(&mut self, depth: usize) -> Option<Token<'a>> {
        self.skip_white();
        let word = self.tokens.word();
        if !word.is_empty() {
            return Some(classify(std::str::from_utf8(word).unwrap_or("")));
        }
        Some(Token::Object(match self.tokens.next_token().ok()?? {
            CosToken::Name(name) => {
                Object::Name(String::from_utf8_lossy(name.as_bytes()).into_owned())
            }
            CosToken::String(string) => Object::String(string.bytes),
            CosToken::DictOpen => self.collection(depth, true),
            CosToken::ArrayOpen => self.collection(depth, false),
            CosToken::DictClose => return Some(Token::Keyword(">>")),
            CosToken::ArrayClose => return Some(Token::Keyword("]")),
            _ => return Some(Token::Keyword("")),
        }))
    }

    fn collection(&mut self, depth: usize, dictionary: bool) -> Object {
        if depth >= self.max_depth {
            self.too_deep = true;
            return Object::Null;
        }
        let mut items: Vec<Object> = Vec::new();
        loop {
            match self.token_at(depth + 1) {
                None => break,
                Some(Token::Keyword("]")) if !dictionary => break,
                Some(Token::Keyword(">>")) if dictionary => break,
                Some(Token::Keyword("R")) => fold_reference(&mut items),
                Some(Token::Keyword(_)) => {}
                Some(Token::Object(object)) => {
                    if self.take_item() {
                        items.push(object);
                    }
                }
            }
        }
        if !dictionary {
            items.shrink_to_fit();
            return Object::Array(items);
        }
        let mut dict = Dict::with_capacity(items.len() / 2);
        let mut items = items.into_iter();
        while let Some(key) = items.next() {
            if let (Object::Name(key), Some(value)) = (key, items.next()) {
                dict.push((key, value));
            }
        }
        Object::Dict(dict)
    }

    pub(super) fn object(&mut self) -> Option<Object> {
        let Token::Object(first) = self.token()? else {
            return None;
        };
        let before = self.tokens.pos;
        let object = match first {
            Object::Dict(dict) => {
                if self.next_word() == b"stream" {
                    return Some(self.stream(dict));
                }
                Object::Dict(dict)
            }
            Object::Number(number) => {
                if self.next_number().is_some()
                    && self.next_word() == b"R"
                    && let Some(number) = whole(number).and_then(|n| u32::try_from(n).ok())
                {
                    return Some(Object::Ref(number));
                }
                Object::Number(number)
            }
            other => other,
        };
        self.reached = self.tokens.pos;
        self.tokens.pos = before;
        Some(object)
    }

    #[inline(never)]
    pub(super) fn next_float(&mut self) -> Option<f64> {
        match self.token()? {
            Token::Object(Object::Number(value)) => Some(value),
            _ => None,
        }
    }

    pub(super) fn next_word(&mut self) -> &'a [u8] {
        self.skip_white();
        self.tokens.word()
    }

    pub(super) fn next_number(&mut self) -> Option<usize> {
        let word = std::str::from_utf8(self.next_word()).ok()?;
        word.parse::<u32>().ok().map(|number| number as usize)
    }

    fn stream(&mut self, dict: Dict) -> Object {
        if self.peek() == Some(b'\r') {
            self.tokens.pos += 1;
        }
        if self.peek() == Some(b'\n') {
            self.tokens.pos += 1;
        }
        let start = self.tokens.pos;
        let declared = get(&dict, "Length")
            .and_then(Object::number)
            .and_then(whole)
            .map(|length| start.saturating_add(length))
            .filter(|&end| word_after(self.tokens.data, end, b"endstream").is_some());
        let end = declared.unwrap_or_else(|| {
            let mut search = start;
            let mut first = None;
            let found = loop {
                let Some(at) = super::find_from(self.tokens.data, search, b"endstream") else {
                    break first.unwrap_or(self.tokens.data.len());
                };
                first.get_or_insert(at);
                search = at + 9;
                if word_after(self.tokens.data, search, b"endobj").is_some() {
                    break at;
                }
            };
            let mut end = found;
            if end > start && self.tokens.data.get(end - 1) == Some(&b'\n') {
                end -= 1;
            }
            if end > start && self.tokens.data.get(end - 1) == Some(&b'\r') {
                end -= 1;
            }
            end
        });
        self.tokens.pos = super::find_from(self.tokens.data, end, b"endstream")
            .map_or(self.tokens.data.len(), |found| found + 9);
        Object::Stream(dict, start, end)
    }
}

pub(super) fn after_white(bytes: &[u8], mut at: usize) -> usize {
    while bytes.get(at).copied().is_some_and(is_whitespace) {
        at += 1;
    }
    at
}

pub(super) fn word_after(bytes: &[u8], at: usize, word: &[u8]) -> Option<usize> {
    let start = after_white(bytes, at);
    bytes
        .get(start..)?
        .starts_with(word)
        .then_some(start + word.len())
}

fn classify(text: &str) -> Token<'_> {
    Token::Object(weavon_ast::match_name! { text,
        "true" => Object::Bool(true),
        "false" => Object::Bool(false),
        "null" => Object::Null,
        _ => match text.parse() {
            Ok(value)
                if text
                    .bytes()
                    .all(|b| b.is_ascii_digit() || matches!(b, b'.' | b'-' | b'+')) =>
            {
                Object::Number(value)
            }
            _ => return Token::Keyword(text),
        },
    })
}

/// Returns the bytes of the hexadecimal digits up to `>`, and stops after
/// `max` bytes and one more. A last digit alone has a zero after it
/// (ISO 32000-1, 7.4.2).
pub(super) fn hex_bytes(data: &[u8], max: u64) -> Vec<u8> {
    let mut digits = data
        .iter()
        .take_while(|&&byte| byte != b'>')
        .filter_map(|&byte| char::from(byte).to_digit(16));
    let mut out = Vec::new();
    while out.len() as u64 <= max
        && let Some(high) = digits.next()
    {
        out.push((high * 16 + digits.next().unwrap_or(0)) as u8);
    }
    out
}

pub(super) fn whole(value: f64) -> Option<usize> {
    (value >= 0.0 && value.fract() == 0.0 && value <= f64::from(u32::MAX)).then_some(value as usize)
}

fn fold_reference(items: &mut Vec<Object>) {
    if items.len() < 2 {
        return;
    }
    let generation = items.pop();
    let number = items.pop();
    if let (Some(Object::Number(number)), Some(Object::Number(_))) = (number, generation)
        && let Some(number) = whole(number).and_then(|number| u32::try_from(number).ok())
    {
        items.push(Object::Ref(number));
    }
}

fn back_ws_and_comments(bytes: &[u8], mut at: usize) -> usize {
    loop {
        let mut crossed_eol = false;
        while at > 0 && bytes.get(at - 1).copied().is_some_and(is_whitespace) {
            crossed_eol |= matches!(bytes[at - 1], b'\n' | b'\r');
            at -= 1;
        }
        if !crossed_eol || at == 0 {
            return at;
        }
        let mut line_start = at;
        while line_start > 0 && !matches!(bytes[line_start - 1], b'\n' | b'\r') {
            line_start -= 1;
        }
        if let Some(pct) = bytes[line_start..at].iter().position(|&b| b == b'%') {
            at = line_start + pct;
        } else {
            return at;
        }
    }
}

pub(super) fn header_before(bytes: &[u8], keyword: usize) -> Option<(u32, usize)> {
    let (number, generation) = weavon_cos::object_header(bytes, keyword, back_ws_and_comments)?;
    let start = number.start;
    let separated = start
        .checked_sub(1)
        .and_then(|before| bytes.get(before))
        .is_none_or(|&byte| is_whitespace(byte) || is_delimiter(byte));
    if generation.end == keyword || !separated {
        return None;
    }
    let number = std::str::from_utf8(bytes.get(number)?).ok()?;
    Some((number.parse().ok()?, start))
}

pub(super) fn text_string(bytes: &[u8]) -> String {
    if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        return super::font::utf16(&rest[..rest.len() & !1]);
    }
    if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return String::from_utf8_lossy(rest).into_owned();
    }
    let mut text = String::new();
    for &byte in bytes {
        match byte {
            0x80..=0xA0 => text.push_str(&PdfString::literal([byte]).to_text()),
            _ => text.push(char::from(byte)),
        }
    }
    text
}

/// Returns the offset of the first byte after `%` of the binary comment
/// line that follows the header (ISO 32000-1, clause 7.5.2).
pub(super) fn binary_comment_offset(bytes: &[u8]) -> Option<usize> {
    let header = super::super::find(bytes.get(..1024).unwrap_or(bytes), b"%PDF-")?;
    let mut at = header;
    while bytes
        .get(at)
        .is_some_and(|&byte| byte != b'\n' && byte != b'\r')
    {
        at += 1;
    }
    while bytes
        .get(at)
        .is_some_and(|&byte| byte == b'\n' || byte == b'\r')
    {
        at += 1;
    }
    (bytes.get(at) == Some(&b'%')).then_some(at + 1)
}

pub(super) fn is_version(text: &str) -> bool {
    let Some(version) = text.strip_prefix("PDF-") else {
        return false;
    };
    let mut parts = version.split('.');
    matches!(
        (parts.next(), parts.next(), parts.next()),
        (Some(major), Some(minor), None)
            if !major.is_empty()
                && !minor.is_empty()
                && major.bytes().chain(minor.bytes()).all(|byte| byte.is_ascii_digit())
    )
}
