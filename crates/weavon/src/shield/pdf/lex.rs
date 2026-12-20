//! The tokens and objects of PDF syntax (ISO 32000-1, clauses 7.2 and 7.3).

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

/// The most strings without an end that a lexer reads again. Each one costs a
/// read to the end of the bytes.
pub(super) const MAX_UNCLOSED: u8 = 8;

/// A comment and the offset of its first byte after `%`.
pub(super) type Comment<'a> = (usize, &'a [u8]);

pub(super) struct Lexer<'a> {
    pub(super) bytes: &'a [u8],
    pub(super) at: usize,
    pub(super) max_depth: usize,
    pub(super) comments: Vec<Comment<'a>>,
    /// Tells if an array or a dictionary nests deeper than `max_depth`, so
    /// the lexer read it as `null`.
    pub(super) too_deep: bool,
    /// The offset after the words that [`Lexer::object`] read past a number or
    /// a dictionary. A reference or a stream does not set it.
    pub(super) reached: usize,
    /// How many more strings without an end the lexer can read again from the
    /// byte after `(`. At 0, each `(` is a word. With `None`, such a string goes
    /// to the end of the bytes.
    pub(super) unclosed_left: Option<u8>,
    /// The collection items and the comments that the lexer can still keep.
    pub(super) items_left: usize,
    pub(super) full: bool,
}

pub(super) fn is_white(byte: u8) -> bool {
    matches!(byte, 0 | b'\t' | b'\n' | 0x0C | b'\r' | b' ')
}

pub(super) fn is_delimiter(byte: u8) -> bool {
    matches!(
        byte,
        b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%'
    )
}

impl<'a> Lexer<'a> {
    #[inline(never)]
    pub(super) fn new(bytes: &'a [u8], at: usize, max_depth: usize) -> Self {
        Lexer {
            bytes,
            at,
            max_depth,
            comments: Vec::new(),
            too_deep: false,
            reached: at,
            unclosed_left: None,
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
        self.bytes.get(self.at).copied()
    }

    pub(super) fn skip_white(&mut self) {
        while let Some(byte) = self.peek() {
            if is_white(byte) {
                self.at += 1;
            } else if byte == b'%' {
                let start = self.at + 1;
                while self
                    .peek()
                    .is_some_and(|byte| byte != b'\n' && byte != b'\r')
                {
                    self.at += 1;
                }
                if let Some(comment) = self.bytes.get(start..self.at)
                    && self.take_item()
                {
                    self.comments.push((start, comment));
                }
            } else {
                break;
            }
        }
    }

    /// Reads to the end and keeps only the comments.
    pub(super) fn skip_to_end(&mut self) {
        loop {
            self.skip_white();
            match self.peek() {
                None => break,
                Some(byte) => {
                    self.at += 1;
                    if byte == b'(' && self.unclosed_left != Some(0) {
                        self.literal();
                    }
                }
            }
        }
    }

    fn word(&mut self) -> &'a [u8] {
        let start = self.at;
        while self
            .peek()
            .is_some_and(|byte| !is_white(byte) && !is_delimiter(byte))
        {
            self.at += 1;
        }
        self.bytes.get(start..self.at).unwrap_or(&[])
    }

    pub(super) fn token(&mut self) -> Option<Token<'a>> {
        self.token_at(0)
    }

    fn token_at(&mut self, depth: usize) -> Option<Token<'a>> {
        self.skip_white();
        let byte = self.peek()?;
        let object = match byte {
            b'/' => {
                self.at += 1;
                Object::Name(self.name())
            }
            b'(' if self.unclosed_left != Some(0) => {
                self.at += 1;
                Object::String(self.literal())
            }
            b'<' if self.bytes.get(self.at + 1) == Some(&b'<') => {
                self.at += 2;
                return Some(Token::Object(self.collection(depth, true)));
            }
            b'<' => {
                self.at += 1;
                Object::String(self.hex())
            }
            b'[' => {
                self.at += 1;
                return Some(Token::Object(self.collection(depth, false)));
            }
            b'(' | b']' | b'>' | b')' | b'{' | b'}' => {
                self.at += 1;
                let token = self.bytes.get(self.at - 1..self.at)?;
                return Some(Token::Keyword(std::str::from_utf8(token).ok()?));
            }
            _ => {
                let word = self.word();
                if word.is_empty() {
                    self.at += 1;
                    return Some(Token::Keyword(""));
                }
                let text = std::str::from_utf8(word).unwrap_or("");
                weavon_ast::match_name! { text,
                    "true" => Object::Bool(true),
                    "false" => Object::Bool(false),
                    "null" => Object::Null,
                    _ => match text.parse::<f64>() {
                        Ok(value)
                            if text
                                .bytes()
                                .all(|b| b.is_ascii_digit() || matches!(b, b'.' | b'-' | b'+')) =>
                        {
                            Object::Number(value)
                        }
                        _ => return Some(Token::Keyword(text)),
                    },
                }
            }
        };
        Some(Token::Object(object))
    }

    fn name(&mut self) -> String {
        let raw = self.word();
        let mut out = Vec::with_capacity(raw.len());
        let mut index = 0;
        while let Some(&byte) = raw.get(index) {
            let escaped = (byte == b'#')
                .then(|| raw.get(index + 1..index + 3))
                .flatten()
                .and_then(|hex| std::str::from_utf8(hex).ok())
                .and_then(|hex| u8::from_str_radix(hex, 16).ok());
            match escaped {
                Some(value) => {
                    out.push(value);
                    index += 3;
                }
                None => {
                    out.push(byte);
                    index += 1;
                }
            }
        }
        String::from_utf8_lossy(&out).into_owned()
    }

    fn literal(&mut self) -> Vec<u8> {
        let mut out = Vec::new();
        let mut depth = 0usize;
        let start = self.at;
        while let Some(byte) = self.peek() {
            self.at += 1;
            match byte {
                b'(' => {
                    depth += 1;
                    out.push(byte);
                }
                b')' if depth == 0 => return out,
                b')' => {
                    depth -= 1;
                    out.push(byte);
                }
                b'\\' => self.escape(&mut out),
                _ => out.push(byte),
            }
        }
        if let Some(left) = &mut self.unclosed_left {
            *left = left.saturating_sub(1);
            self.at = start;
            out.clear();
        }
        out
    }

    fn escape(&mut self, out: &mut Vec<u8>) {
        let Some(byte) = self.peek() else {
            return;
        };
        self.at += 1;
        match byte {
            b'n' => out.push(b'\n'),
            b'r' => out.push(b'\r'),
            b't' => out.push(b'\t'),
            b'b' => out.push(8),
            b'f' => out.push(12),
            b'\r' => {
                if self.peek() == Some(b'\n') {
                    self.at += 1;
                }
            }
            b'\n' => {}
            b'0'..=b'7' => {
                let mut value = u32::from(byte - b'0');
                for _ in 0..2 {
                    match self.peek() {
                        Some(digit @ b'0'..=b'7') => {
                            value = value * 8 + u32::from(digit - b'0');
                            self.at += 1;
                        }
                        _ => break,
                    }
                }
                out.push(u8::try_from(value & 0xFF).unwrap_or(0));
            }
            other => out.push(other),
        }
    }

    fn hex(&mut self) -> Vec<u8> {
        let rest = self.bytes.get(self.at..).unwrap_or_default();
        let (bytes, used) = super::filter::ascii_hex(rest, rest.len());
        self.at += used;
        bytes
    }

    fn collection(&mut self, depth: usize, dictionary: bool) -> Object {
        if depth >= self.max_depth {
            self.too_deep = true;
            return Object::Null;
        }
        let mut items: Vec<Object> = Vec::new();
        loop {
            self.skip_white();
            if dictionary && self.bytes.get(self.at..self.at + 2) == Some(b">>") {
                self.at += 2;
                break;
            }
            match self.token_at(depth + 1) {
                None => break,
                Some(Token::Keyword("]")) if !dictionary => break,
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
        let before = self.at;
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
        self.reached = self.at;
        self.at = before;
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
        self.word()
    }

    pub(super) fn next_number(&mut self) -> Option<usize> {
        let word = std::str::from_utf8(self.next_word()).ok()?;
        word.parse::<u32>().ok().map(|number| number as usize)
    }

    fn stream(&mut self, dict: Dict) -> Object {
        if self.peek() == Some(b'\r') {
            self.at += 1;
        }
        if self.peek() == Some(b'\n') {
            self.at += 1;
        }
        let start = self.at;
        let declared = get(&dict, "Length")
            .and_then(Object::number)
            .and_then(whole)
            .map(|length| start.saturating_add(length))
            .filter(|end| {
                let mut probe = *end;
                while self.bytes.get(probe).copied().is_some_and(is_white) {
                    probe += 1;
                }
                self.bytes.get(probe..probe + 9) == Some(b"endstream")
            });
        let end = declared.unwrap_or_else(|| {
            let mut search = start;
            let mut first = None;
            let found = loop {
                let Some(at) = super::find_from(self.bytes, search, b"endstream") else {
                    break first.unwrap_or(self.bytes.len());
                };
                first.get_or_insert(at);
                let mut probe = at + 9;
                while self.bytes.get(probe).copied().is_some_and(is_white) {
                    probe += 1;
                }
                if self.bytes.get(probe..probe + 6) == Some(b"endobj") {
                    break at;
                }
                search = at + 9;
            };
            let mut end = found;
            if end > start && self.bytes.get(end - 1) == Some(&b'\n') {
                end -= 1;
            }
            if end > start && self.bytes.get(end - 1) == Some(&b'\r') {
                end -= 1;
            }
            end
        });
        self.at = super::find_from(self.bytes, end, b"endstream")
            .map_or(self.bytes.len(), |found| found + 9);
        Object::Stream(dict, start, end)
    }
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
        while at > 0 && bytes.get(at - 1).copied().is_some_and(is_white) {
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

pub(super) fn object_header(bytes: &[u8], keyword: usize) -> Option<(u32, usize)> {
    let mut at = keyword;
    let back_digits = |at: &mut usize| {
        let end = *at;
        while *at > 0 && bytes.get(*at - 1).is_some_and(u8::is_ascii_digit) {
            *at -= 1;
        }
        end - *at
    };
    let after_gen = back_ws_and_comments(bytes, at);
    if after_gen == at {
        return None;
    }
    at = after_gen;
    if back_digits(&mut at) == 0 {
        return None;
    }
    let after_num = back_ws_and_comments(bytes, at);
    if after_num == at {
        return None;
    }
    at = after_num;
    let number_end = at;
    if back_digits(&mut at) == 0 {
        return None;
    }
    if at > 0
        && bytes
            .get(at - 1)
            .is_some_and(|&byte| !is_white(byte) && !is_delimiter(byte))
    {
        return None;
    }
    let number = std::str::from_utf8(bytes.get(at..number_end)?)
        .ok()?
        .parse()
        .ok()?;
    Some((number, at))
}

pub(super) fn text_string(bytes: &[u8]) -> String {
    if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        return super::font::utf16(&rest[..rest.len() & !1]);
    }
    if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return String::from_utf8_lossy(rest).into_owned();
    }
    bytes.iter().map(|&byte| pdf_doc_char(byte)).collect()
}

/// Maps one byte of PDFDocEncoding (ISO 32000-1, Annex D) to its character.
fn pdf_doc_char(byte: u8) -> char {
    const HIGH: [char; 33] = [
        '\u{2022}', '\u{2020}', '\u{2021}', '\u{2026}', '\u{2014}', '\u{2013}', '\u{0192}',
        '\u{2044}', '\u{2039}', '\u{203A}', '\u{2212}', '\u{2030}', '\u{201E}', '\u{201C}',
        '\u{201D}', '\u{2018}', '\u{2019}', '\u{201A}', '\u{2122}', '\u{FB01}', '\u{FB02}',
        '\u{0141}', '\u{0152}', '\u{0160}', '\u{0178}', '\u{017D}', '\u{0131}', '\u{0142}',
        '\u{0153}', '\u{0161}', '\u{017E}', '\u{FFFD}', '\u{20AC}',
    ];
    match byte {
        0x80..=0xA0 => HIGH
            .get(usize::from(byte - 0x80))
            .copied()
            .unwrap_or('\u{FFFD}'),
        _ => char::from(byte),
    }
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
