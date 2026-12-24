use weavon_core::shared::{is_haskell_alphanum, named_entity};

use super::*;

mod attributes;

struct CompactLexer<'a> {
    input: &'a str,
    /// The byte offset of the current character.
    byte: usize,
    tokens: Vec<CompactToken>,
    attrs: Vec<CompactAttr>,
    arena: String,
    wide_spans: Vec<(usize, usize)>,
    text: TextBuf,
    text_start: usize,
    /// The last lookup of each group of entity names.
    entities: [(&'a str, Option<&'static str>); 32],
    /// Conservative hint: `true` when every emitted tag and attribute name is
    /// already in Pandoc's canonical form (ASCII lowercase without namespace
    /// prefix, or uppercase `<!...>` declaration).
    all_canonical: bool,
}

/// Splits `input` into a `Copy`, zero-drop [`CompactTokens`] stream along with
/// a conservative `all_canonical` hint.
pub fn tokenize_compact(input: &str) -> (CompactTokens, bool) {
    // Conservative capacity estimates avoid a full pre-pass over `input` and
    // prevent adversarial over-reservation on inputs like `<=======...`.
    let token_cap = (input.len() / 8).clamp(16, 1 << 20);
    let attr_cap = (input.len() / 24).clamp(8, 1 << 19);
    let mut lexer = CompactLexer {
        input,
        byte: 0,
        tokens: Vec::with_capacity(token_cap),
        attrs: Vec::with_capacity(attr_cap),
        arena: String::new(),
        wide_spans: Vec::new(),
        text: TextBuf::Empty,
        text_start: 0,
        entities: [("", None); 32],
        all_canonical: true,
    };
    lexer.data();
    (
        CompactTokens {
            tokens: lexer.tokens,
            attrs: lexer.attrs,
            arena: lexer.arena,
            wide_spans: lexer.wide_spans,
        },
        lexer.all_canonical,
    )
}

/// The `isAlpha` function of GHC, which accepts the Unicode categories L*.
pub fn is_haskell_alpha(c: char) -> bool {
    is_haskell_alphanum(c) && !c.is_numeric()
}

#[inline]
fn is_white(c: char) -> bool {
    c.is_ascii() && (BYTE_FLAGS[c as usize] & FLAG_WHITE) != 0
}

impl<'a> CompactLexer<'a> {
    #[inline]
    fn eof(&self) -> bool {
        self.byte >= self.input.len()
    }

    #[inline]
    fn head_byte(&self) -> u8 {
        self.input.as_bytes().get(self.byte).copied().unwrap_or(0)
    }

    /// Returns true when the character at `byte` starts a tag name.
    #[inline]
    fn alpha_at(&self, byte: usize) -> bool {
        match self.input.as_bytes().get(byte) {
            Some(b) if b.is_ascii() => b.is_ascii_alphabetic(),
            Some(_) => {
                let rest = self.input.get(byte..).unwrap_or("");
                rest.chars().next().is_some_and(is_haskell_alpha)
            }
            None => false,
        }
    }

    /// The current character, or NUL at the end of the input as upstream does.
    #[inline]
    fn head(&self) -> char {
        match self.input.as_bytes().get(self.byte) {
            Some(&b) if b < 0x80 => char::from(b),
            Some(_) => self
                .input
                .get(self.byte..)
                .and_then(|rest| rest.chars().next())
                .unwrap_or('\0'),
            None => '\0',
        }
    }

    #[inline]
    fn advance(&mut self) {
        if let Some(&b) = self.input.as_bytes().get(self.byte) {
            if b < 0x80 {
                self.byte += 1;
            } else {
                let c = self
                    .input
                    .get(self.byte..)
                    .and_then(|rest| rest.chars().next())
                    .unwrap_or('\0');
                self.byte += c.len_utf8();
            }
        }
    }

    /// Returns true and moves over ASCII `word` when the input continues with it.
    #[inline]
    fn eat(&mut self, word: &str) -> bool {
        let end = self.byte.saturating_add(word.len());
        if self.input.as_bytes().get(self.byte..end) != Some(word.as_bytes()) {
            return false;
        }
        self.byte = end;
        true
    }

    /// Advances over consecutive ASCII whitespace bytes.
    #[inline]
    fn skip_white(&mut self) {
        let bytes = self.input.as_bytes();
        let mut i = self.byte;
        while i < bytes.len() && (BYTE_FLAGS[usize::from(bytes[i])] & FLAG_WHITE) != 0 {
            i += 1;
        }
        self.byte = i;
    }

    /// Advances until a byte has any flag in `mask` set, or EOF, and returns
    /// the bitwise OR of `BYTE_FLAGS` across all consumed bytes.
    #[inline]
    fn scan_until_mask(&mut self, mask: u8) -> u8 {
        let bytes = self.input.as_bytes();
        let mut or_flags = 0;
        let mut i = self.byte;
        while i < bytes.len() {
            let flags = BYTE_FLAGS[usize::from(bytes[i])];
            if (flags & mask) != 0 {
                break;
            }
            or_flags |= flags;
            i += 1;
        }
        self.byte = i;
        or_flags
    }

    /// Advances until `stop` or EOF. `stop` must be ASCII.
    #[inline]
    fn scan_until_byte(&mut self, stop: u8) {
        self.byte = find_byte(self.input.as_bytes(), self.byte, stop);
    }

    #[inline]
    fn push_text_range(&mut self, range: std::ops::Range<usize>, start: usize) {
        if range.is_empty() {
            return;
        }
        if self.text.is_empty() {
            self.text_start = start;
        }
        self.text.push_range(self.input, &mut self.arena, range);
    }

    #[inline]
    fn push_text_char_ref(&mut self, char_ref: CharRef, start: usize) {
        if self.text.is_empty() {
            self.text_start = start;
        }
        self.text
            .push_char_ref(self.input, &mut self.arena, char_ref);
    }

    /// Emits the buffered text as one token that ends at byte `end`.
    #[inline]
    fn flush_text(&mut self, end: usize) {
        if !self.text.is_empty() {
            self.push_buffered_text(end);
        }
    }

    #[inline(never)]
    fn push_buffered_text(&mut self, end: usize) {
        let text = self.text.span(&self.arena, &mut self.wide_spans);
        self.text = TextBuf::Empty;
        self.tokens.push(CompactToken::new(
            CompactKind::Text,
            text,
            to_byte_span(self.text_start, end),
            AttrRange::default(),
        ));
    }

    #[inline]
    fn push_token(&mut self, kind: CompactKind, text: TextSpan, attrs: AttrRange, start: usize) {
        self.flush_text(self.byte);
        self.tokens.push(CompactToken::new(
            kind,
            text,
            to_byte_span(start, self.byte),
            attrs,
        ));
    }

    /// The data state: text, character references and the start of markup.
    fn data(&mut self) {
        while let Some(&head) = self.input.as_bytes().get(self.byte) {
            let mark = self.byte;
            if head == b'&' {
                self.byte += 1;
                let decoded = self.char_ref(mark);
                self.push_text_char_ref(decoded, mark);
            } else if head == b'<' || self.text_run(mark) {
                self.markup(self.byte);
            }
        }
        self.flush_text(self.byte);
    }

    /// Moves over text up to the next `&` or `<` and appends it. Returns true
    /// when a tag follows.
    #[inline]
    fn text_run(&mut self, mark: usize) -> bool {
        let bytes = self.input.as_bytes();
        let end = find_two_bytes(bytes, mark + 1, b'<', b'&');
        self.byte = end;
        if !self.text.is_empty() {
            self.text.push_range(self.input, &mut self.arena, mark..end);
            return false;
        }
        let tag_follows = bytes.get(end) == Some(&b'<')
            && match bytes.get(end + 1) {
                Some(b'/') => bytes.get(end + 2).is_some_and(u8::is_ascii_alphabetic),
                next => next.is_some_and(u8::is_ascii_alphabetic),
            };
        if tag_follows || end == bytes.len() {
            let span = encode_span(mark, end - mark, false, &mut self.wide_spans);
            self.tokens.push(CompactToken::new(
                CompactKind::Text,
                span,
                to_byte_span(mark, end),
                AttrRange::default(),
            ));
        } else {
            self.text_start = mark;
            self.text = TextBuf::Slice(mark, end);
        }
        tag_follows
    }

    /// Reads the markup or the text from the `<` at `mark`.
    #[inline]
    fn markup(&mut self, mark: usize) {
        let Some((name_start, kind)) = self.plain_name(mark).or_else(|| self.odd_name(mark)) else {
            return;
        };
        let name_len = self.byte - name_start;
        let name = encode_span(name_start, name_len, false, &mut self.wide_spans);
        let mut end = TagEnd::Plain;
        let mut attrs = AttrRange::default();
        if self.head_byte() == b'>' {
            self.byte += 1;
        } else {
            let name_end = self.byte;
            let first = self.attrs.len();
            if kind != TagKind::Open || !self.plain_attributes() {
                // An attribute value can go to the end of the arena, after the text.
                self.flush_text(name_end);
                end = self.odd_attributes(kind);
            }
            if kind == TagKind::Close {
                self.attrs.truncate(first);
            } else {
                attrs = AttrRange {
                    start: u32::try_from(first).unwrap_or(u32::MAX),
                    len: u32::try_from(self.attrs.len() - first).unwrap_or(u32::MAX),
                };
            }
        }
        let token_kind = if kind == TagKind::Close {
            CompactKind::Close
        } else {
            CompactKind::Open
        };
        self.push_token(token_kind, name, attrs, mark);
        if end == TagEnd::SelfClose && kind != TagKind::Close {
            self.push_token(CompactKind::Close, name, AttrRange::default(), mark);
        } else if end == TagEnd::Plain && kind == TagKind::Script {
            self.script_body();
        }
    }

    /// Moves to the end of the name of an open or close tag when the name is
    /// canonical and does not start with `script`.
    #[inline]
    fn plain_name(&mut self, mark: usize) -> Option<(usize, TagKind)> {
        let bytes = self.input.as_bytes();
        let (start, kind) = if bytes.get(mark + 1) == Some(&b'/') {
            (mark + 2, TagKind::Close)
        } else {
            (mark + 1, TagKind::Open)
        };
        if !bytes.get(start)?.is_ascii_lowercase() {
            return None;
        }
        let mut end = start + 1;
        while BYTE_FLAGS[usize::from(*bytes.get(end)?)] & (FLAG_NAME_END | FLAG_NON_CANONICAL) == 0
        {
            end += 1;
        }
        if BYTE_FLAGS[usize::from(bytes[end])] & FLAG_NON_CANONICAL != 0
            || (kind == TagKind::Open && bytes[start..end].starts_with(b"script"))
        {
            return None;
        }
        self.byte = end;
        Some((start, kind))
    }

    /// Reads all other markup from the `<` at `mark`. Returns the start and
    /// the kind of a tag after it moves to the end of the tag name.
    #[inline(never)]
    fn odd_name(&mut self, mark: usize) -> Option<(usize, TagKind)> {
        let bytes = self.input.as_bytes();
        let start = mark + 1;
        self.byte = start;
        let (name_start, kind) = match self.head_byte() {
            b'/' => {
                self.byte += 1;
                let odd = matches!(self.head_byte(), b'?' | b'!');
                if !odd && !self.alpha_at(self.byte) {
                    if self.head_byte() == b'>' {
                        self.byte += 1;
                    } else if !self.eof() {
                        self.bogus_comment(mark);
                        return None;
                    }
                    self.push_text_range(mark..self.byte, mark);
                    return None;
                }
                (self.byte, TagKind::Close)
            }
            b'!' => {
                self.byte += 1;
                if self.alpha_at(self.byte) {
                    (start, TagKind::Decl)
                } else {
                    if self.eat("--") {
                        self.comment(mark);
                    } else if self.eat("[CDATA[") {
                        self.cdata();
                    } else {
                        self.bogus_comment(mark);
                    }
                    return None;
                }
            }
            b'?' if self.alpha_at(start + 1) => (start, TagKind::Xml),
            b's' | b'S' if self.at_script() => (start, TagKind::Script),
            head => {
                if self.alpha_at(start) {
                    (start, TagKind::Open)
                } else {
                    self.byte += usize::from(matches!(head, b'>' | b'?'));
                    self.push_text_range(mark..self.byte, mark);
                    return None;
                }
            }
        };
        self.byte = name_start + 1;
        let xml_end = if kind == TagKind::Xml { FLAG_XML_Q } else { 0 };
        let flags = self.scan_until_mask(FLAG_NAME_END | xml_end);
        self.all_canonical &= if kind == TagKind::Decl {
            bytes[name_start + 1..self.byte]
                .iter()
                .all(|b| b.is_ascii() && !b.is_ascii_lowercase())
        } else {
            (flags | BYTE_FLAGS[usize::from(bytes[name_start])]) & FLAG_NON_CANONICAL == 0
        };
        Some((name_start, kind))
    }

    /// Returns true when the input continues with `script` and the end of a tag name.
    fn at_script(&self) -> bool {
        // Only ASCII letters have the lower case of a letter of `script`.
        let bytes = self.input.as_bytes();
        if !bytes
            .get(self.byte..self.byte + 6)
            .is_some_and(|word| word.eq_ignore_ascii_case(b"script"))
        {
            return false;
        }
        match bytes.get(self.byte + 6) {
            None => true,
            Some(&b) => (BYTE_FLAGS[usize::from(b)] & (FLAG_NAME_END | FLAG_XML_Q)) != 0,
        }
    }

    #[inline(never)]
    fn bogus_comment(&mut self, mark: usize) {
        let start = self.byte;
        self.scan_until_byte(b'>');
        let end = self.byte;
        self.byte += usize::from(self.head_byte() == b'>');
        let span = encode_span(start, end - start, false, &mut self.wide_spans);
        self.push_token(CompactKind::Comment, span, AttrRange::default(), mark);
    }

    #[inline(never)]
    fn cdata(&mut self) {
        while !self.eof() {
            if self.eat("]]>") {
                return;
            }
            let mark = self.byte;
            if self.head_byte() == b']' {
                self.byte += 1;
            } else {
                self.scan_until_byte(b']');
            }
            self.push_text_range(mark..self.byte, mark);
        }
    }

    /// The comment states of upstream, after `<!--`.
    #[inline(never)]
    fn comment(&mut self, mark: usize) {
        // Flush any buffered text before writing comment content into `self.arena`.
        self.flush_text(self.byte);
        #[derive(Clone, Copy)]
        enum State {
            Start,
            StartDash,
            Comment,
            EndDash,
            End,
            EndBang,
            EndSpace,
        }
        let mut text = TextBuf::Empty;
        let mut state = State::Start;
        loop {
            if self.eof() {
                break;
            }
            if matches!(state, State::Comment) && self.head_byte() != b'-' {
                let start = self.byte;
                self.scan_until_byte(b'-');
                text.push_range(self.input, &mut self.arena, start..self.byte);
                continue;
            }
            let c_start = self.byte;
            let c = self.head();
            self.advance();
            let c_end = self.byte;
            state = match (state, c) {
                (State::Start, '-') => State::StartDash,
                (State::Start | State::StartDash, '>') => break,
                (State::Start, _) => {
                    text.push_range(self.input, &mut self.arena, c_start..c_end);
                    State::Comment
                }
                (State::StartDash | State::EndDash, '-') => State::End,
                (State::StartDash | State::EndDash, _) => {
                    text.push_range(self.input, &mut self.arena, (c_start - 1)..c_end);
                    State::Comment
                }
                (State::Comment, '-') => State::EndDash,
                (State::Comment, _) => {
                    text.push_range(self.input, &mut self.arena, c_start..c_end);
                    State::Comment
                }
                (State::End | State::EndBang | State::EndSpace, '>') => break,
                (State::End, '-') => {
                    text.push_str(self.input, &mut self.arena, "-");
                    State::End
                }
                (State::End, '!') => State::EndBang,
                (State::End, _) => {
                    text.push_range(self.input, &mut self.arena, (c_start - 2)..c_end);
                    if is_white(c) {
                        State::EndSpace
                    } else {
                        State::Comment
                    }
                }
                (State::EndBang, '-') => {
                    text.push_str(self.input, &mut self.arena, "--!");
                    State::EndDash
                }
                (State::EndBang, _) => {
                    text.push_str(self.input, &mut self.arena, "--!");
                    text.push_range(self.input, &mut self.arena, c_start..c_end);
                    State::Comment
                }
                (State::EndSpace, '-') => State::EndDash,
                (State::EndSpace, _) => {
                    text.push_range(self.input, &mut self.arena, c_start..c_end);
                    if is_white(c) {
                        State::EndSpace
                    } else {
                        State::Comment
                    }
                }
            };
        }
        let content = text.span(&self.arena, &mut self.wide_spans);
        self.push_token(CompactKind::Comment, content, AttrRange::default(), mark);
    }

    /// The content of a `script` element: text up to `</script`.
    #[inline(never)]
    fn script_body(&mut self) {
        let bytes = self.input.as_bytes();
        while self.byte < bytes.len() {
            if bytes[self.byte] == b'<' && bytes.get(self.byte + 1) == Some(&b'/') {
                let start = self.byte;
                self.byte += 2;
                let closes = self.at_script();
                self.byte = start;
                if closes {
                    return;
                }
            }
            let mark = self.byte;
            if bytes[mark] == b'<' {
                self.byte = mark + 1;
            } else {
                self.scan_until_byte(b'<');
            }
            self.push_text_range(mark..self.byte, mark);
        }
    }

    /// Reads the character reference after the `&` at `amp_start` and returns
    /// its decoded form.
    #[inline(never)]
    fn char_ref(&mut self, amp_start: usize) -> CharRef {
        if self.head_byte() == b'#' {
            let number_start = self.byte;
            self.byte += 1;
            let hex = matches!(self.head_byte(), b'x' | b'X');
            if hex {
                self.byte += 1;
            }
            let radix = if hex { 16 } else { 10 };
            let mut value: u32 = 0;
            let digits_start = self.byte;
            while let Some(digit) = char::from(self.head_byte()).to_digit(radix) {
                value = value.saturating_mul(radix).saturating_add(digit);
                self.byte += 1;
            }
            if self.byte == digits_start {
                self.byte = number_start;
                return CharRef::Verbatim(amp_start, number_start);
            }
            self.byte += usize::from(self.head_byte() == b';');
            // A Haskell `Text` cannot hold a surrogate: it stores U+FFFD.
            let c = match value {
                0xD800..=0xDFFF => char::REPLACEMENT_CHARACTER,
                _ => char::from_u32(value).unwrap_or('?'),
            };
            return CharRef::Char(c);
        }
        if !self.alpha_at(self.byte) {
            return CharRef::Verbatim(amp_start, self.byte);
        }
        let name_start = self.byte;
        let bytes = self.input.as_bytes();
        while self.byte < bytes.len() {
            let cur_b = bytes[self.byte];
            if cur_b < 0x80 {
                if (BYTE_FLAGS[usize::from(cur_b)] & FLAG_ENTITY_CHAR) == 0 {
                    break;
                }
                self.byte += 1;
            } else {
                let c = self.head();
                if !is_haskell_alphanum(c) {
                    break;
                }
                self.byte += c.len_utf8();
            }
        }
        self.byte += usize::from(self.head_byte() == b';');
        let name = self.input.get(name_start..self.byte).unwrap_or("");
        let group = name
            .bytes()
            .fold(0u8, |sum, b| sum.wrapping_mul(63).wrapping_add(b));
        let entity = &mut self.entities[usize::from(group >> 3)];
        if entity.0 != name {
            *entity = (name, named_entity(name));
        }
        match entity.1 {
            Some(text) => CharRef::Static(text),
            None => CharRef::Verbatim(amp_start, self.byte),
        }
    }
}
