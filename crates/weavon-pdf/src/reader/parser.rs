//! Shared reader values and PDF diagnostics.

use std::ops::Range;
use std::rc::Rc;

use weavon_ast::SortCold as _;
use weavon_core::Error;
use weavon_cos::read::{ReadFault, Value};
use weavon_cos::{Name, ObjRef, PdfString, StringForm};
pub(crate) use weavon_cos::{is_delimiter, is_whitespace as is_white};

use crate::BoxError;

/// A PDF dictionary. The keys are names without the leading slash, kept sorted.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Dict(Vec<(String, Object)>);

impl Dict {
    pub(crate) fn new() -> Self {
        Self(Vec::new())
    }

    fn index_of(&self, key: &str) -> Result<usize, usize> {
        self.0.binary_search_by(|(k, _)| k.as_str().cmp(key))
    }

    pub(crate) fn get(&self, key: &str) -> Option<&Object> {
        let idx = self.index_of(key).ok()?;
        self.0.get(idx).map(|(_, v)| v)
    }

    #[inline(never)]
    pub(crate) fn get_name(&self, key: &str) -> Option<&str> {
        self.get(key)?.as_name()
    }

    #[inline(never)]
    pub(crate) fn get_i64(&self, key: &str) -> Option<i64> {
        self.get(key)?.as_i64()
    }

    #[inline(never)]
    pub(crate) fn get_f64(&self, key: &str) -> Option<f64> {
        self.get(key)?.as_f64()
    }

    pub(crate) fn contains_key(&self, key: &str) -> bool {
        self.get(key).is_some()
    }

    pub(crate) fn insert(&mut self, key: String, value: Object) -> Option<Object> {
        match self.index_of(&key) {
            Ok(idx) => Some(std::mem::replace(&mut self.0[idx].1, value)),
            Err(idx) => {
                self.0.insert(idx, (key, value));
                None
            }
        }
    }

    pub(crate) fn insert_if_absent(&mut self, key: String, value: Object) {
        if let Err(idx) = self.index_of(&key) {
            self.0.insert(idx, (key, value));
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
        self.get(key).unwrap_or_else(|| panic!("missing key {key}"))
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

#[cold]
pub(crate) fn read_error(error: ReadFault<'_>) -> BoxError {
    match error {
        ReadFault::Lex(StringForm::Hex) => parse_error(note!("unterminated hexadecimal string")),
        ReadFault::Lex(_) => parse_error(note!("unterminated literal string")),
        ReadFault::Tokens => parse_error_str(cold!("the data has more tokens than the limit")),
        ReadFault::Depth(limit) => parse_error(say!("objects nest deeper than {} levels", limit)),
        ReadFault::End => parse_error(note!("unexpected end of data")),
        ReadFault::EndArray => parse_error(note!("unterminated array")),
        ReadFault::EndDict => parse_error(note!("unterminated dictionary")),
        ReadFault::Keyword(word) => parse_error(say!(
            "unexpected keyword `{}`",
            String::from_utf8_lossy(word)
        )),
        ReadFault::Closing => parse_error(note!("unexpected closing delimiter")),
        _ => parse_error(note!("invalid object")),
    }
}

impl From<i64> for Object {
    fn from(value: i64) -> Self {
        Self::Int(value)
    }
}

impl From<f64> for Object {
    fn from(value: f64) -> Self {
        Self::Real(value)
    }
}

impl Value for Object {
    const NULL: Self = Self::Null;
    const BOOL: fn(bool) -> Self = Self::Bool;
    const NAME: fn(Name) -> Self = |name| Self::Name(name.into_string_lossy().into());
    const STRING: fn(PdfString) -> Self = |string| Self::Str(string.bytes.into());
    const ARRAY: fn(Vec<Self>) -> Self = |items| Self::Array(items.into());
    const REF: fn(ObjRef) -> Self = |reference| Self::Ref(reference.num, reference.generation);

    fn dict(entries: Vec<(Name, Self)>) -> Self {
        let mut entries: Vec<_> = entries
            .into_iter()
            .map(|(key, value)| (key.into_string_lossy(), value))
            .collect();
        entries.sort_cold_by(|(a, _), (b, _)| a.cmp(b));
        entries.dedup_by(|next, kept| {
            let same = next.0 == kept.0;
            if same {
                std::mem::swap(next, kept);
            }
            same
        });
        entries.shrink_to_fit();
        Self::Dict(Rc::new(Dict(entries)))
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
    use crate::PdfResult as Result;
    use weavon_cos::read::Counted;

    fn parse(text: &[u8]) -> Result<Object> {
        Counted::new(text, 0, 16, usize::MAX)
            .object_as::<Object>()
            .map_err(read_error)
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
            let mut parser = Counted::new(bytes, 0, 1, usize::MAX);
            assert_eq!(parser.object().unwrap(), weavon_cos::Object::Int(1));
            assert_eq!((parser.pos(), parser.tokens()), (1, count));
        }
        let mut parser = Counted::new(b"1 0 Q", 0, 1, 2);
        assert!(
            parser
                .object()
                .map_err(read_error)
                .unwrap_err()
                .to_string()
                .contains("more tokens")
        );
        assert_eq!((parser.pos(), parser.tokens()), (3, 2));
    }

    #[test]
    fn only_opening_a_container_spends_depth() {
        assert!(Counted::new(b"[true]", 0, 1, usize::MAX).object().is_ok());
        for input in [b"[[]]".as_slice(), b"<< /a [] >>"] {
            assert!(
                Counted::new(input, 0, 1, usize::MAX)
                    .object()
                    .map_err(read_error)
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
