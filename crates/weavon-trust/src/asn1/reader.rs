use std::fmt;

/// The bytes are not the DER that a certificate or a signature must have.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
// A thin reference, so that a result with a slice fits in two registers.
pub struct DerError(pub(crate) &'static &'static str);

impl fmt::Display for DerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "the DER data is not valid ({})", self.0)
    }
}

impl std::error::Error for DerError {}

pub(crate) type Result<T> = std::result::Result<T, DerError>;

const LONG_TAG: u8 = 0x1F;
const MAX_LENGTH_BYTES: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Tlv<'a> {
    pub(crate) tag: u8,
    pub(crate) value: &'a [u8],
    pub(crate) whole: &'a [u8],
}

#[derive(Debug, Clone)]
pub(crate) struct Reader<'a> {
    rest: &'a [u8],
}

impl<'a> Reader<'a> {
    pub(crate) fn new(bytes: &'a [u8]) -> Self {
        Reader { rest: bytes }
    }

    pub(crate) fn only(bytes: &'a [u8], tag: u8) -> Result<&'a [u8]> {
        let mut reader = Reader::new(bytes);
        let value = reader.value(tag)?;
        reader.finish()?;
        Ok(value)
    }

    pub(crate) fn enter_only(bytes: &'a [u8], tag: u8) -> Result<Self> {
        Reader::only(bytes, tag).map(Reader::new)
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.rest.is_empty()
    }

    pub(crate) fn any(&mut self) -> Result<Tlv<'a>> {
        let (tag, header, len) = header(self.rest)?;
        let end = header + len;
        let whole = self
            .rest
            .get(..end)
            .ok_or(DerError(&"a value ends after its data"))?;
        self.rest = &self.rest[end..];
        Ok(Tlv {
            tag,
            value: &whole[header..],
            whole,
        })
    }

    pub(crate) fn expect(&mut self, tag: u8) -> Result<Tlv<'a>> {
        self.optional(tag)?
            .ok_or(DerError(&"a value has another type"))
    }

    pub(crate) fn optional(&mut self, tag: u8) -> Result<Option<Tlv<'a>>> {
        match self.rest.first() {
            Some(&found) if found == tag => self.any().map(Some),
            _ => Ok(None),
        }
    }

    pub(crate) fn value(&mut self, tag: u8) -> Result<&'a [u8]> {
        self.expect(tag).map(|found| found.value)
    }

    /// Returns the value with its tag and its length.
    pub(crate) fn whole(&mut self, tag: u8) -> Result<&'a [u8]> {
        self.expect(tag).map(|found| found.whole)
    }

    pub(crate) fn enter(&mut self, tag: u8) -> Result<Reader<'a>> {
        self.value(tag).map(Reader::new)
    }

    pub(crate) fn finish(&self) -> Result<()> {
        match self.is_empty() {
            true => Ok(()),
            false => Err(DerError(&"more data follows the last value")),
        }
    }
}

fn header(bytes: &[u8]) -> Result<(u8, usize, usize)> {
    let (&[tag, first], rest) = bytes
        .split_first_chunk::<2>()
        .ok_or(DerError(&"the data ends before a value"))?;
    if tag & LONG_TAG == LONG_TAG {
        return Err(DerError(&"a tag number is above 30"));
    }
    if first < 0x80 {
        return Ok((tag, 2, usize::from(first)));
    }
    let count = usize::from(first & 0x7F);
    if count == 0 || count > MAX_LENGTH_BYTES {
        return Err(DerError(&"a length has an indefinite or a large form"));
    }
    let digits = rest
        .get(..count)
        .ok_or(DerError(&"the data ends in a length"))?;
    let len = digits
        .iter()
        .fold(0usize, |len, &byte| len << 8 | usize::from(byte));
    if digits[0] == 0 || len < 0x80 {
        return Err(DerError(&"a length is not in its shortest form"));
    }
    let header = 2 + count;
    match header.checked_add(len) {
        Some(_) => Ok((tag, header, len)),
        None => Err(DerError(&"a length has an indefinite or a large form")),
    }
}

pub(crate) fn integer(value: &[u8]) -> Result<&[u8]> {
    match value {
        [] => Err(DerError(&"an integer has no byte")),
        [0, 0..=0x7F, ..] | [0xFF, 0x80..=0xFF, ..] => {
            Err(DerError(&"an integer is not in its shortest form"))
        }
        _ => Ok(value),
    }
}

pub(crate) fn unsigned(value: &[u8]) -> Result<&[u8]> {
    match integer(value)? {
        [0, rest @ ..] => Ok(rest),
        [0x80..=0xFF, ..] => Err(DerError(&"an integer is negative")),
        digits => Ok(digits),
    }
}

pub(crate) fn saturating_number(value: &[u8]) -> Result<u64> {
    let digits = unsigned(value)?;
    Ok(digits.iter().fold(0, |number: u64, &digit| {
        number.saturating_mul(256).saturating_add(u64::from(digit))
    }))
}

/// Returns the value of a BOOLEAN, which DER writes as `0x00` or `0xFF`.
pub(crate) fn boolean(value: &[u8]) -> Result<bool> {
    match value {
        [0] => Ok(false),
        [0xFF] => Ok(true),
        _ => Err(DerError(&"a BOOLEAN has another byte than 0x00 or 0xFF")),
    }
}
