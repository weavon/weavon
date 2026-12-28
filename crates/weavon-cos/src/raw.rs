use crate::cursor::Cursor;
use crate::error::{CosError, Result};
use crate::map::CosSet;
use crate::parser::{Build, Parser, Value, check_object, parse_header};
use crate::{
    CosDoc, Limit, Name, ObjRef, Object, ParsePolicy, PdfString, Revision, Token, XrefEntry,
    XrefKind, parse_raw_object,
};

/// The original text of one numeric token, including its sign and zeros.
/// Only the PDF parser constructs this value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawNumber(pub(crate) Box<str>);

impl RawNumber {
    /// Returns the token without surrounding white space.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// A direct PDF object that retains repeated keys and number spellings.
/// Names and strings have the same decoded bytes as in [`Object`].
/// Use [`crate::parse_raw_object`] to read one and [`crate::write_raw_object`]
/// to write one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RawObject {
    /// `null`.
    Null,
    /// `true` or `false`.
    Bool(bool),
    /// An integer or real number in its original spelling.
    Number(RawNumber),
    /// A name.
    Name(Name),
    /// A literal or hexadecimal string.
    String(PdfString),
    /// An array in source order.
    Array(Vec<RawObject>),
    /// A dictionary in source order.
    Dict(RawDict),
    /// An indirect reference.
    Ref(ObjRef),
}

impl RawObject {
    /// Returns the dictionary, if any.
    pub fn as_dict(&self) -> Option<&RawDict> {
        match self {
            Self::Dict(dict) => Some(dict),
            _ => None,
        }
    }

    /// Returns the source spelling if this is a number.
    pub fn as_number_text(&self) -> Option<&str> {
        match self {
            Self::Number(number) => Some(number.as_str()),
            _ => None,
        }
    }
}

/// Every entry in a PDF dictionary. Lookups compare the decoded name bytes
/// and include explicit [`RawObject::Null`] values.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawDict(Vec<(Name, RawObject)>);

/// Takes the dictionary entries in source order, including repeated keys and nulls.
pub fn into_raw_entries(dict: RawDict) -> Vec<(Name, RawObject)> {
    dict.0
}

impl RawDict {
    /// Returns all entries in source order, including repeated keys.
    pub fn entries(&self) -> &[(Name, RawObject)] {
        &self.0
    }

    /// Visits each value of `key` in source order.
    pub fn values<'a>(&'a self, key: &[u8]) -> impl DoubleEndedIterator<Item = &'a RawObject> {
        self.0
            .iter()
            .filter(move |(name, _)| name.as_bytes() == key)
            .map(|(_, value)| value)
    }

    /// Returns the first value of `key`.
    pub fn get_first(&self, key: &[u8]) -> Option<&RawObject> {
        self.values(key).next()
    }

    /// Returns the last value of `key`.
    pub fn get_last(&self, key: &[u8]) -> Option<&RawObject> {
        self.values(key).next_back()
    }

    /// Returns whether this dictionary contains any repeated key.
    pub fn has_duplicates(&self) -> bool {
        let mut keys = CosSet::new();
        self.0.iter().any(|(key, _)| !keys.insert(key))
    }
}

impl Value for RawObject {
    const NULL: Self = Self::Null;
    const BOOL: fn(bool) -> Self = Self::Bool;
    const NAME: fn(Name) -> Self = Self::Name;
    const STRING: fn(PdfString) -> Self = Self::String;
    const ARRAY: fn(Vec<Self>) -> Self = Self::Array;
    const REF: fn(ObjRef) -> Self = Self::Ref;

    fn dict(entries: Vec<(Name, Self)>) -> Self {
        Self::Dict(RawDict(entries))
    }
}

impl Build for RawObject {
    fn next(cur: &mut Cursor<'_>) -> Result<Option<Token<'static>>> {
        cur.next_value_token::<true>()
    }

    fn number(cur: &Cursor<'_>, _: Object) -> Result<Self> {
        let text = std::str::from_utf8(cur.token_bytes())
            .map_err(|_| CosError::malformed(cur.token_start(), "invalid number"))?;
        Ok(Self::Number(RawNumber(text.into())))
    }
}

impl CosDoc<'_> {
    /// Reads the body of an indexed object with all keys and number spellings.
    /// For a stream this returns its dictionary without reading the data or
    /// resolving the length. A missing reference gives [`RawObject::Null`].
    ///
    /// # Errors
    ///
    /// The errors of [`CosDoc::get_object`] for the body or its object stream.
    pub fn get_raw_object(&self, r: ObjRef) -> Result<RawObject> {
        let limits = self.limits();
        limits.check()?;
        if limits.max_ref_depth == 0 {
            return Err(CosError::Limit(Limit::RefDepth));
        }
        let repair = limits.policy == ParsePolicy::Repair;
        match self.xref_entry(r.num) {
            Some(XrefEntry::InUse { offset, generation })
                if repair || generation == r.generation =>
            {
                let mut cur = Cursor::new(self.source(), offset, limits);
                check_object(parse_header(&mut cur)?, r, limits.policy, offset)?;
                Parser::new(&mut cur).object(0)
            }
            Some(XrefEntry::Compressed { .. }) if repair || r.generation == 0 => {
                let bytes = self.compressed_bytes(r.num)?.ok_or(CosError::DamagedXref)?;
                parse_raw_object(bytes.as_ref(), limits)
            }
            _ => Ok(RawObject::Null),
        }
    }

    /// Reads the original trailer of a revision, including repeated keys.
    /// A cross-reference stream supplies its dictionary. A repair scan
    /// synthesizes a trailer and has no indexed trailer to read.
    ///
    /// # Errors
    ///
    /// The errors of [`CosDoc::open`] for this cross-reference section.
    pub fn raw_trailer(&self, revision: &Revision) -> Result<Option<RawDict>> {
        let Some(offset) = revision.xref.offset() else {
            return Ok(None);
        };
        let mut cur = Cursor::new(self.source(), offset, self.limits());
        if matches!(revision.xref, XrefKind::Stream { .. }) {
            parse_header(&mut cur)?;
        } else {
            crate::xref::skip_table(&mut cur)?;
        }
        match Parser::new(&mut cur).object(0)? {
            RawObject::Dict(dict) => Ok(Some(dict)),
            _ => Err(CosError::malformed(
                offset,
                "the trailer is not a dictionary",
            )),
        }
    }
}
