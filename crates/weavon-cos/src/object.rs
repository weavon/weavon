use crate::gather::Gather as _;
use std::fmt;

use crate::map::CosMap;

/// The number and the generation of an indirect object, as in `12 0 R`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ObjRef {
    /// The object number.
    pub num: u32,
    /// The generation number.
    pub generation: u16,
}

impl ObjRef {
    /// Returns the reference to object `num` of generation `generation`.
    pub const fn new(num: u32, generation: u16) -> Self {
        ObjRef { num, generation }
    }
}

impl fmt::Display for ObjRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {} R", self.num, self.generation)
    }
}

/// A PDF name, as its bytes after the `#XX` escapes and without the slash.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub struct Name(Vec<u8>);

impl Name {
    /// Decodes the name as UTF-8 and replaces invalid sequences.
    pub fn into_string_lossy(self) -> String {
        String::from_utf8(self.0)
            .unwrap_or_else(|error| String::from_utf8_lossy(error.as_bytes()).into_owned())
    }

    /// Returns the name with these bytes.
    pub fn new(bytes: impl Into<Vec<u8>>) -> Self {
        Name(bytes.into())
    }

    /// Returns the bytes of the name.
    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }

    /// Returns the bytes of the name.
    pub fn into_bytes(self) -> Vec<u8> {
        self.0
    }
}

impl From<&str> for Name {
    fn from(text: &str) -> Self {
        Name(text.as_bytes().to_vec())
    }
}

impl From<&[u8]> for Name {
    fn from(bytes: &[u8]) -> Self {
        Name(bytes.to_vec())
    }
}

/// The form of a string in the PDF syntax.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum StringForm {
    /// A literal string in parentheses, as in `(text)`.
    #[default]
    Literal,
    /// A hexadecimal string in angle brackets, as in `<74657874>`.
    Hex,
}

/// A PDF string. It holds its bytes after the escapes, and the form to
/// write.
///
/// The form stays through a read and a write, so the placeholder of a
/// signature value keeps its hexadecimal form.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub struct PdfString {
    /// The bytes of the string.
    pub bytes: Vec<u8>,
    /// The form of the string in the PDF syntax.
    pub form: StringForm,
}

impl PdfString {
    /// Decodes UTF-16BE, UTF-16LE or UTF-8 if the string starts with the
    /// corresponding byte order mark. Otherwise, it uses PDFDocEncoding.
    /// Invalid characters become U+FFFD.
    pub fn to_text(&self) -> String {
        crate::text::decode(&self.bytes)
    }

    /// Returns a literal string with these bytes.
    pub fn literal(bytes: impl Into<Vec<u8>>) -> Self {
        PdfString {
            bytes: bytes.into(),
            form: StringForm::Literal,
        }
    }

    /// Returns a hexadecimal string with these bytes.
    pub fn hex(bytes: impl Into<Vec<u8>>) -> Self {
        PdfString {
            bytes: bytes.into(),
            form: StringForm::Hex,
        }
    }
}

/// A PDF dictionary. The entries keep their order, and each key occurs once.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Dict(Vec<(Name, Object)>);

/// Consumes a dictionary in entry order, including explicit null values.
pub fn into_entries(dict: Dict) -> Vec<(Name, Object)> {
    dict.0
}

const SMALL_DICT: usize = 16;

impl Dict {
    /// Returns an empty dictionary.
    pub fn new() -> Self {
        Dict(Vec::new())
    }

    /// Returns the number of entries.
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Returns `true` when the dictionary has no entry.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Returns the value of `key`. A key with the value `null` counts as
    /// absent (ISO 32000-1, 7.3.7).
    #[inline(never)]
    pub fn get(&self, key: &[u8]) -> Option<&Object> {
        self.0
            .iter()
            .find(|(name, _)| name.as_bytes() == key)
            .map(|(_, value)| value)
            .filter(|value| !matches!(value, Object::Null))
    }

    /// Sets the value of `key`, and returns the old value. A key that
    /// exists keeps its place in the order.
    pub fn insert(&mut self, key: impl Into<Name>, value: Object) -> Option<Object> {
        self.insert_inner(key.into(), value)
    }

    #[inline(never)]
    fn insert_inner(&mut self, key: Name, value: Object) -> Option<Object> {
        match self.0.iter_mut().find(|(name, _)| *name == key) {
            Some((_, slot)) => Some(std::mem::replace(slot, value)),
            None => {
                self.0.push((key, value));
                None
            }
        }
    }

    #[inline(never)]
    pub(crate) fn set(&mut self, key: &str, value: Object) {
        self.insert_inner(Name::from(key), value);
    }

    #[inline(never)]
    pub(crate) fn insert_name(&mut self, key: &str, name: &str) {
        self.insert_inner(Name::from(key), Object::Name(Name::from(name)));
    }

    /// Removes `key`, and returns its value.
    #[inline(never)]
    pub fn remove(&mut self, key: &[u8]) -> Option<Object> {
        let index = self.0.iter().position(|(name, _)| name.as_bytes() == key)?;
        Some(self.0.remove(index).1)
    }

    /// Returns the entries in their order.
    pub fn iter(&self) -> impl Iterator<Item = (&Name, &Object)> {
        self.0.iter().map(|(name, value)| (name, value))
    }

    /// Returns the value of `key` when it is an integer.
    #[inline(never)]
    pub fn get_int(&self, key: &[u8]) -> Option<i64> {
        self.get(key).and_then(Object::as_int)
    }

    /// Returns the value of `key` when it is a name.
    #[inline(never)]
    pub fn get_name(&self, key: &[u8]) -> Option<&Name> {
        self.get(key).and_then(Object::as_name)
    }

    /// Returns the value of `key` when it is an indirect reference.
    #[inline(never)]
    pub fn get_ref(&self, key: &[u8]) -> Option<ObjRef> {
        self.get(key).and_then(Object::as_reference)
    }

    /// Returns `true` when `key` has the name `name`, as in `/Type /Page`.
    #[inline(never)]
    pub fn has_name(&self, key: &[u8], name: &[u8]) -> bool {
        self.get_name(key)
            .is_some_and(|found| found.as_bytes() == name)
    }
}

impl FromIterator<(Name, Object)> for Dict {
    /// Collects the entries. A later entry with a repeated key replaces the
    /// value of the first one and keeps its place.
    fn from_iter<I: IntoIterator<Item = (Name, Object)>>(iter: I) -> Self {
        Dict::from_entries(iter.into_iter().gather())
    }
}

impl Dict {
    fn from_entries(entries: Vec<(Name, Object)>) -> Self {
        let mut out: Vec<(Name, Object)> = Vec::with_capacity(entries.len());
        if entries.len() <= SMALL_DICT {
            for (key, value) in entries {
                match out.iter_mut().find(|(name, _)| *name == key) {
                    Some((_, slot)) => *slot = value,
                    None => out.push((key, value)),
                }
            }
        } else {
            let mut places: CosMap<Name, usize> = CosMap::with_capacity(entries.len());
            for (key, value) in entries {
                match places.get(&key) {
                    Some(&place) => out[place].1 = value,
                    None => {
                        places.insert(key.clone(), out.len());
                        out.push((key, value));
                    }
                }
            }
        }
        Dict(out)
    }
}

/// A direct PDF object. A stream is never direct, so it is an [`Indirect`].
#[derive(Debug, Clone, PartialEq)]
pub enum Object {
    /// `null`.
    Null,
    /// `true` or `false`.
    Bool(bool),
    /// An integer.
    Int(i64),
    /// A real number.
    Real(f64),
    /// A name, as in `/Type`.
    Name(Name),
    /// A string.
    String(PdfString),
    /// An array.
    Array(Vec<Object>),
    /// A dictionary.
    Dict(Dict),
    /// An indirect reference, as in `12 0 R`.
    Ref(ObjRef),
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

impl Object {
    /// Returns the value of a boolean.
    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Object::Bool(value) => Some(*value),
            _ => None,
        }
    }

    /// Returns the value of an integer.
    pub fn as_int(&self) -> Option<i64> {
        match self {
            Object::Int(value) => Some(*value),
            _ => None,
        }
    }

    /// Returns the value of an integer or a real number.
    pub fn as_number(&self) -> Option<f64> {
        match self {
            Object::Int(value) => Some(*value as f64),
            Object::Real(value) => Some(*value),
            _ => None,
        }
    }

    /// Returns a name.
    pub fn as_name(&self) -> Option<&Name> {
        match self {
            Object::Name(name) => Some(name),
            _ => None,
        }
    }

    /// Returns a string.
    pub fn as_string(&self) -> Option<&PdfString> {
        match self {
            Object::String(string) => Some(string),
            _ => None,
        }
    }

    /// Returns the items of an array.
    pub fn as_array(&self) -> Option<&[Object]> {
        match self {
            Object::Array(items) => Some(items),
            _ => None,
        }
    }

    /// Returns a dictionary.
    pub fn as_dict(&self) -> Option<&Dict> {
        match self {
            Object::Dict(dict) => Some(dict),
            _ => None,
        }
    }

    /// Returns an indirect reference.
    #[inline(never)]
    pub fn as_reference(&self) -> Option<ObjRef> {
        match self {
            Object::Ref(r) => Some(*r),
            _ => None,
        }
    }
}

/// A stream of the source. It holds its dictionary and the place of its
/// data.
///
/// The data stays in the source until
/// [`CosDoc::decode_stream`](crate::CosDoc::decode_stream) reads it.
#[derive(Debug, Clone, PartialEq)]
pub struct StreamRef {
    /// The stream dictionary.
    pub dict: Dict,
    /// The offset of the first data byte in the source.
    pub data_offset: u64,
    /// The number of data bytes, before any filter decodes them.
    pub data_len: u64,
}

/// The value of an indirect object, which is a direct object or a stream.
#[derive(Debug, Clone, PartialEq)]
pub enum Indirect {
    /// A direct object.
    Object(Object),
    /// A stream.
    Stream(StreamRef),
}

impl Indirect {
    /// Returns the direct object.
    pub fn as_object(&self) -> Option<&Object> {
        match self {
            Indirect::Object(object) => Some(object),
            Indirect::Stream(_) => None,
        }
    }

    /// Returns the stream.
    pub fn as_stream(&self) -> Option<&StreamRef> {
        match self {
            Indirect::Stream(stream) => Some(stream),
            Indirect::Object(_) => None,
        }
    }

    /// Returns the dictionary of a dictionary object or of a stream.
    pub fn dict(&self) -> Option<&Dict> {
        match self {
            Indirect::Object(object) => object.as_dict(),
            Indirect::Stream(stream) => Some(&stream.dict),
        }
    }
}
