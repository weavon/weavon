//! The PDF object syntax: the lexer and the object parser.
//!
//! The lexer turns bytes into tokens. The parser turns tokens into
//! [`Object`] values. The parser limits the nesting depth of arrays and
//! dictionaries, so hostile input cannot overflow the stack.

use std::ops::Range;
use std::rc::Rc;

use weavon_ast::SortCold as _;
use weavon_core::Error;
use weavon_cos::{CosError, ParsePolicy};
pub(crate) use weavon_cos::{is_delimiter, is_whitespace as is_white};

use crate::{BoxError, PdfResult as Result};

/// A PDF dictionary. The keys are names without the leading slash, kept sorted.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Dict(Vec<(String, Object)>);

impl Dict {
    pub(crate) fn new() -> Self {
        Self(Vec::new())
    }

    pub(crate) fn get(&self, key: &str) -> Option<&Object> {
        let idx = self.0.binary_search_by(|(k, _)| k.as_str().cmp(key)).ok()?;
        self.0.get(idx).map(|(_, v)| v)
    }

    pub(crate) fn contains_key(&self, key: &str) -> bool {
        self.0
            .binary_search_by(|(k, _)| k.as_str().cmp(key))
            .is_ok()
    }

    pub(crate) fn insert(&mut self, key: String, value: Object) -> Option<Object> {
        match self.0.binary_search_by(|(k, _)| k.as_str().cmp(&key)) {
            Ok(idx) => Some(std::mem::replace(&mut self.0[idx].1, value)),
            Err(idx) => {
                self.0.insert(idx, (key, value));
                None
            }
        }
    }

    pub(crate) fn insert_if_absent(&mut self, key: String, value: Object) {
        if !self.contains_key(&key) {
            self.insert(key, value);
        }
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = (&String, &Object)> {
        self.0.iter().map(|(k, v)| (k, v))
    }

    pub(super) fn iter_mut(&mut self) -> impl Iterator<Item = (&str, &mut Object)> {
        self.0.iter_mut().map(|(key, value)| (key.as_str(), value))
    }

    pub(crate) fn values(&self) -> impl Iterator<Item = &Object> {
        self.0.iter().map(|(_, v)| v)
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(crate) fn len(&self) -> usize {
        self.0.len()
    }
}

impl IntoIterator for Dict {
    type Item = (String, Object);
    type IntoIter = std::vec::IntoIter<(String, Object)>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.into_iter()
    }
}

impl Extend<(String, Object)> for Dict {
    fn extend<T: IntoIterator<Item = (String, Object)>>(&mut self, iter: T) {
        for (k, v) in iter {
            self.insert(k, v);
        }
    }
}

#[cfg(test)]
impl std::ops::Index<&str> for Dict {
    type Output = Object;

    fn index(&self, key: &str) -> &Self::Output {
        let idx = self
            .0
            .binary_search_by(|(k, _)| k.as_str().cmp(key))
            .unwrap_or_else(|_| panic!("missing key {key}"));
        &self.0[idx].1
    }
}

impl<'a> IntoIterator for &'a Dict {
    type Item = (&'a String, &'a Object);
    type IntoIter = std::iter::Map<
        std::slice::Iter<'a, (String, Object)>,
        fn(&'a (String, Object)) -> (&'a String, &'a Object),
    >;

    fn into_iter(self) -> Self::IntoIter {
        self.0.iter().map(|(k, v)| (k, v))
    }
}

/// A stream: its dictionary and the byte range of its raw data in the file.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Stream {
    pub(crate) dict: Rc<Dict>,
    pub(crate) data: Range<usize>,
    /// The object number and the generation of a stream in an encrypted
    /// file. They give the key of its data.
    pub(crate) crypt: Option<(u32, u16)>,
}

/// One PDF object.
///
/// Names, strings, arrays, dictionaries and streams share their data
/// through [`Rc`], so a copy of an object is a pointer copy. The object cache, the
/// inherited page attributes and each lookup of a resource dictionary
/// copy objects often, and a copy must not grow with the object size.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Object {
    Null,
    Bool(bool),
    Int(i64),
    Real(f64),
    Name(Rc<str>),
    Str(Rc<[u8]>),
    Array(Rc<[Object]>),
    Dict(Rc<Dict>),
    /// An indirect reference: the object number and the generation.
    Ref(u32, u16),
    Stream(Rc<Stream>),
}

impl Object {
    pub(crate) fn as_i64(&self) -> Option<i64> {
        match self {
            Object::Int(value) => Some(*value),
            Object::Real(value) if value.is_finite() => Some(*value as i64),
            _ => None,
        }
    }

    pub(crate) fn as_f64(&self) -> Option<f64> {
        match self {
            Object::Int(value) => Some(*value as f64),
            Object::Real(value) if value.is_finite() => Some(*value),
            _ => None,
        }
    }

    pub(crate) fn as_name(&self) -> Option<&str> {
        match self {
            Object::Name(name) => Some(name),
            _ => None,
        }
    }

    pub(crate) fn as_bytes(&self) -> Option<&[u8]> {
        match self {
            Object::Str(bytes) => Some(bytes),
            _ => None,
        }
    }

    pub(crate) fn as_array(&self) -> Option<&[Object]> {
        match self {
            Object::Array(items) => Some(items),
            _ => None,
        }
    }

    /// Returns the dictionary of a dictionary or of a stream.
    #[inline(never)]
    pub(crate) fn as_dict(&self) -> Option<&Dict> {
        self.shared_dict().map(|dict| &**dict)
    }

    /// Returns the shared dictionary of a dictionary or of a stream.
    #[inline(never)]
    pub(crate) fn shared_dict(&self) -> Option<&Rc<Dict>> {
        match self {
            Object::Dict(dict) => Some(dict),
            Object::Stream(stream) => Some(&stream.dict),
            _ => None,
        }
    }

    /// Returns the object number of an indirect reference.
    pub(crate) fn ref_id(&self) -> Option<u32> {
        match self {
            Object::Ref(id, _) => Some(*id),
            _ => None,
        }
    }

    pub(crate) fn is_null(&self) -> bool {
        matches!(self, Object::Null)
    }
}

/// Returns a parse error with a message.
pub(crate) fn parse_error(message: impl Into<String>) -> BoxError {
    parse_error_str(&message.into())
}

#[cold]
#[inline(never)]
fn parse_error_str(message: &str) -> BoxError {
    BoxError(Box::new(Error::Parse(
        weavon_ast::join_text!("PDF: ", message).into(),
    )))
}

fn token_limit() -> BoxError {
    parse_error_str(cold!("the data has more tokens than the limit"))
}

fn kernel_error(error: &CosError) -> BoxError {
    match error {
        CosError::Malformed {
            reason: "a hexadecimal string has no closing bracket",
            ..
        } => parse_error(note!("unterminated hexadecimal string")),
        _ => parse_error(note!("unterminated literal string")),
    }
}

/// One token of PDF syntax.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Token<'a> {
    Int(i64),
    Real(f64),
    Name(String),
    Str(Vec<u8>),
    ArrayOpen,
    ArrayClose,
    DictOpen,
    DictClose,
    /// A bare word, such as `obj`, `R`, `true` or a content operator.
    Keyword(&'a [u8]),
}

/// The lexer. Each call to [`Lexer::next`] moves `pos` forward by at least
/// one byte or returns `None` at the end.
pub(crate) struct Lexer<'a> {
    pub(crate) data: &'a [u8],
    pub(crate) pos: usize,
    /// The number of tokens that the lexer returned, the tokens inside
    /// arrays and dictionaries included.
    pub(crate) tokens: usize,
    /// The largest value of `tokens`. After it, [`Lexer::next`] returns an
    /// error, also inside an array.
    pub(crate) max_tokens: usize,
}

impl<'a> Lexer<'a> {
    pub(crate) fn new(data: &'a [u8], pos: usize) -> Self {
        Lexer {
            data,
            pos,
            tokens: 0,
            max_tokens: usize::MAX,
        }
    }

    /// Returns `true` when the lexer stopped at `max_tokens`.
    pub(crate) fn at_token_limit(&self) -> bool {
        self.tokens >= self.max_tokens
    }

    fn kernel(&self) -> weavon_cos::Lexer<'a> {
        weavon_cos::Lexer::new(self.data, self.pos, ParsePolicy::Repair)
    }

    /// Skips white space and comments.
    pub(crate) fn skip_white(&mut self) {
        let mut lexer = self.kernel();
        lexer.skip_space();
        self.pos = lexer.pos;
    }

    /// Returns the next token, or `None` at the end of the data.
    pub(crate) fn next(&mut self) -> Result<Option<Token<'a>>> {
        if self.at_token_limit() {
            return Err(token_limit());
        }
        let mut lexer = self.kernel();
        let token = lexer.next_token();
        self.pos = lexer.pos;
        let Some(token) = token.map_err(|error| kernel_error(&error))? else {
            return Ok(None);
        };
        self.tokens += 1;
        Ok(Some(match token {
            weavon_cos::Token::Int(value) => Token::Int(value),
            weavon_cos::Token::Real(value) => Token::Real(value),
            weavon_cos::Token::Name(name) => Token::Name(
                String::from_utf8(name.into_bytes())
                    .unwrap_or_else(|error| String::from_utf8_lossy(error.as_bytes()).into_owned()),
            ),
            weavon_cos::Token::String(string) => Token::Str(string.bytes),
            weavon_cos::Token::ArrayOpen => Token::ArrayOpen,
            weavon_cos::Token::ArrayClose => Token::ArrayClose,
            weavon_cos::Token::DictOpen => Token::DictOpen,
            weavon_cos::Token::DictClose => Token::DictClose,
            weavon_cos::Token::Keyword(word) => Token::Keyword(word),
        }))
    }
}

/// The object parser.
pub(crate) struct Parser<'a> {
    pub(crate) lexer: Lexer<'a>,
    max_depth: usize,
}

impl<'a> Parser<'a> {
    pub(crate) fn new(data: &'a [u8], pos: usize, max_depth: usize) -> Self {
        Parser {
            lexer: Lexer::new(data, pos),
            max_depth,
        }
    }

    /// Parses the next object. The end of the data is an error.
    pub(crate) fn object(&mut self) -> Result<Object> {
        match self.lexer.next()? {
            Some(token) => self.object_from(token, 0),
            None => Err(parse_error(note!("unexpected end of data"))),
        }
    }

    /// Parses an object that starts with `token`.
    pub(crate) fn object_from(&mut self, token: Token<'a>, depth: usize) -> Result<Object> {
        Ok(match token {
            Token::Int(value) => self.maybe_reference(value)?,
            Token::Real(value) => Object::Real(value),
            Token::Name(name) => Object::Name(name.into()),
            Token::Str(bytes) => Object::Str(bytes.into()),
            Token::ArrayOpen => {
                self.check_depth(depth)?;
                let mut items = Vec::new();
                while let Some(token) = self.item()? {
                    items.push(self.object_from(token, depth + 1)?);
                }
                Object::Array(items.into())
            }
            Token::DictOpen => {
                self.check_depth(depth)?;
                Object::Dict(Rc::new(self.dict_body(depth)?))
            }
            Token::Keyword(b"true") => Object::Bool(true),
            Token::Keyword(b"false") => Object::Bool(false),
            Token::Keyword(b"null") => Object::Null,
            Token::Keyword(word) => {
                return Err(parse_error(say!(
                    "unexpected keyword `{}`",
                    String::from_utf8_lossy(&word[..word.len().min(32)])
                )));
            }
            Token::ArrayClose | Token::DictClose => {
                return Err(parse_error(note!("unexpected closing delimiter")));
            }
        })
    }

    pub(super) fn item(&mut self) -> Result<Option<Token<'a>>> {
        match self.lexer.next()? {
            None => Err(parse_error(note!("unterminated array"))),
            Some(Token::ArrayClose) => Ok(None),
            token => Ok(token),
        }
    }

    pub(super) fn entry(&mut self) -> Result<Option<(String, Token<'a>)>> {
        loop {
            let key = match self.lexer.next()? {
                None => return Err(parse_error(note!("unterminated dictionary"))),
                Some(Token::DictClose) => return Ok(None),
                Some(Token::Name(key)) => key,
                Some(_) => continue,
            };
            return match self.lexer.next()? {
                None => Err(parse_error(note!("unterminated dictionary"))),
                Some(Token::DictClose) => Ok(None),
                Some(token) => Ok(Some((key, token))),
            };
        }
    }

    pub(super) fn check_depth(&self, depth: usize) -> Result<()> {
        if depth >= self.max_depth {
            return Err(parse_error(say!(
                "objects nest deeper than {} levels",
                self.max_depth
            )));
        }
        Ok(())
    }

    fn dict_body(&mut self, depth: usize) -> Result<Dict> {
        let mut entries = Vec::new();
        while let Some((key, token)) = self.entry()? {
            entries.push((key, self.object_from(token, depth + 1)?));
        }
        entries.sort_cold_by(|(a, _), (b, _)| a.cmp(b));
        // The last value of a key applies.
        entries.dedup_by(|next, kept| {
            let same = next.0 == kept.0;
            if same {
                std::mem::swap(next, kept);
            }
            same
        });
        entries.shrink_to_fit();
        Ok(Dict(entries))
    }

    /// Reads `n g R` as a reference. Any other input after the first
    /// integer stays unread.
    fn maybe_reference(&mut self, value: i64) -> Result<Object> {
        let save = self.lexer.pos;
        if let Ok(id) = u32::try_from(value)
            && let Some(Token::Int(generation)) = self.lookahead()?
            && let Ok(generation) = u16::try_from(generation)
            && let Some(Token::Keyword(b"R")) = self.lookahead()?
        {
            return Ok(Object::Ref(id, generation));
        }
        self.lexer.pos = save;
        Ok(Object::Int(value))
    }

    /// Returns `None` for bytes that are no token. The token limit is an error.
    fn lookahead(&mut self) -> Result<Option<Token<'a>>> {
        if self.lexer.at_token_limit() {
            return Err(token_limit());
        }
        Ok(self.lexer.next().unwrap_or(None))
    }
}

/// Returns the first position of `needle` in `haystack` at or after `from`.
pub(crate) fn find(haystack: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    if needle.is_empty() || from >= haystack.len() {
        return None;
    }
    haystack
        .get(from..)?
        .windows(needle.len())
        .position(|window| window == needle)
        .map(|index| index + from)
}

/// Returns the last position of `needle` in `haystack`.
pub(crate) fn rfind(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || needle.len() > haystack.len() {
        return None;
    }
    haystack
        .windows(needle.len())
        .rposition(|window| window == needle)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &[u8]) -> Result<Object> {
        Parser::new(text, 0, 16).object()
    }

    #[test]
    fn repaired_keys_compare_after_lossy_decoding() {
        let object =
            parse(b"<< stray 3 /#FF 1 /K /old /#FE 2 /K null /#FF /#80 /dangling >>").unwrap();
        let dict = object.as_dict().unwrap();
        assert_eq!(dict.len(), 2);
        assert_eq!(dict["K"], Object::Null);
        assert_eq!(dict["\u{fffd}"].as_name(), Some("\u{fffd}"));
    }

    #[test]
    fn failed_references_keep_the_token_charge() {
        for (bytes, count) in [
            (&b"1 0 Q"[..], 3),
            (b"1 65536 R", 2),
            (b"1 -1 R", 2),
            (b"1 0.0 R", 2),
            (b"1 (", 1),
        ] {
            let mut parser = Parser::new(bytes, 0, 1);
            assert_eq!(parser.object().unwrap(), Object::Int(1));
            assert_eq!((parser.lexer.pos, parser.lexer.tokens), (1, count));
        }
        let mut parser = Parser::new(b"1 0 Q", 0, 1);
        parser.lexer.max_tokens = 2;
        assert!(
            parser
                .object()
                .unwrap_err()
                .to_string()
                .contains("more tokens")
        );
        assert_eq!((parser.lexer.pos, parser.lexer.tokens), (3, 2));
    }

    #[test]
    fn only_opening_a_container_spends_depth() {
        assert!(Parser::new(b"[true]", 0, 1).object().is_ok());
        for input in [b"[[]]".as_slice(), b"<< /a [] >>"] {
            assert!(
                Parser::new(input, 0, 1)
                    .object()
                    .unwrap_err()
                    .to_string()
                    .contains("deeper than 1")
            );
        }
    }

    #[test]
    fn parses_each_object_kind() {
        let object = parse(
            b"<< /A 1 /B -2.5 /C (a\\(b\\)\\101\\n) /D <48 6 > /E [true false null] /F 3 0 R /G#20H /x >>",
        )
        .unwrap();
        let dict = object.as_dict().unwrap();
        assert_eq!(dict["A"], Object::Int(1));
        assert_eq!(dict["B"], Object::Real(-2.5));
        assert_eq!(dict["C"], Object::Str(b"a(b)A\n".as_slice().into()));
        assert_eq!(dict["D"], Object::Str([0x48, 0x60].as_slice().into()));
        assert_eq!(
            dict["E"],
            Object::Array(vec![Object::Bool(true), Object::Bool(false), Object::Null].into())
        );
        assert_eq!(dict["F"], Object::Ref(3, 0));
        assert_eq!(dict["G H"], Object::Name("x".into()));
    }

    #[test]
    fn balanced_parentheses_stay_in_literal_strings() {
        assert_eq!(
            parse(b"(a (b) c)").unwrap(),
            Object::Str(b"a (b) c".as_slice().into())
        );
    }

    #[test]
    fn rejects_deep_nesting_and_unterminated_input() {
        let deep = "[".repeat(100) + &"]".repeat(100);
        assert!(parse(deep.as_bytes()).is_err());
        assert!(parse(b"(abc").is_err());
        assert!(parse(b"<< /A [1 2").is_err());
    }

    #[test]
    fn integers_without_r_stay_integers() {
        let object = parse(b"[1 0 2 0 R 5]").unwrap();
        assert_eq!(
            object,
            Object::Array(
                vec![
                    Object::Int(1),
                    Object::Int(0),
                    Object::Ref(2, 0),
                    Object::Int(5)
                ]
                .into()
            )
        );
    }
}
