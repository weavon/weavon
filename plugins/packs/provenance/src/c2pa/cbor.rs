//! CBOR data (RFC 8949), read with caps on the depth and on the number of
//! values, and written with the shortest form of each integer and length.

use std::borrow::Cow;

use weavon_plugin_kit::compare;
use weavon_plugin_kit::doc::copy;
use weavon_plugin_kit::work::{Kept, Work, check_fuel, push, sort_by};
use weavon_plugin_sdk::{Failure, has_room};

use super::jumbf::is_padding;

/// The deepest nesting of arrays, maps, and tags.
pub const MAX_DEPTH: usize = 32;

// The measured fuel of each step, with one tenth more.
const UNITS_PER_VALUE: u64 = 430;
const UNITS_PER_HALF_FLOAT: u64 = 110;
const UNITS_PER_STRING: u64 = 560;
const UNITS_PER_TEXT_BYTE: u64 = 36;
const UNITS_PER_LIST: u64 = 600;
const UNITS_PER_TAG: u64 = 400;
/// The fuel to compare a key, and a byte of the key, with a different key.
const UNITS_PER_KEY: u64 = 300;
const UNITS_PER_KEY_BYTE: u64 = 10;
/// The fuel to encode one byte of a key that is not a string.
const UNITS_PER_ENCODED_BYTE: u64 = 200;

/// A CBOR value.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    /// An integer from -2^64 to 2^64 - 1.
    Int(i128),
    /// A byte string.
    Bytes(Vec<u8>),
    /// A text.
    Text(String),
    /// A list.
    Array(Vec<Value>),
    /// A map, in the order of the data.
    Map(Vec<(Value, Value)>),
    /// A value with a tag.
    Tag(u64, Box<Value>),
    /// `true` or `false`.
    Bool(bool),
    /// A floating-point number.
    Float(f64),
    /// `null`.
    Null,
    /// `undefined`, which has the number 23, or a simple value with no meaning.
    Simple(u8),
}

impl Value {
    /// The value of the key `key` of a map.
    pub fn get(&self, key: &str) -> Option<&Value> {
        let is_key = |known: &Value| matches!(known, Value::Text(text) if text == key);
        self.find(is_key)
    }

    /// The value of the integer key `key` of a map.
    pub fn get_int(&self, key: i128) -> Option<&Value> {
        self.find(|known| *known == Value::Int(key))
    }

    fn find(&self, is_key: impl Fn(&Value) -> bool) -> Option<&Value> {
        let Value::Map(entries) = self else {
            return None;
        };
        let entry = entries.iter().find(|(key, _)| is_key(key));
        entry.map(|(_, value)| value)
    }

    /// The text of a text value, with or without a tag.
    pub fn as_text(&self) -> Option<&str> {
        match self {
            Value::Text(text) => Some(text),
            Value::Tag(_, value) => value.as_text(),
            _ => None,
        }
    }

    /// The bytes of a byte string.
    pub fn as_bytes(&self) -> Option<&[u8]> {
        match self {
            Value::Bytes(bytes) => Some(bytes),
            _ => None,
        }
    }

    /// An integer that is not negative.
    pub fn as_u64(&self) -> Option<u64> {
        match self {
            Value::Int(number) => u64::try_from(*number).ok(),
            _ => None,
        }
    }

    /// The values of a list, or no value.
    pub fn items(&self) -> &[Value] {
        match self {
            Value::Array(items) => items,
            _ => &[],
        }
    }

    /// A map with text keys.
    pub fn map<'k>(entries: impl IntoIterator<Item = (&'k str, Value)>) -> Value {
        let entries = entries.into_iter();
        Value::Map(entries.map(|(key, value)| (key.into(), value)).collect())
    }

    /// Writes the value. The entries of a map keep their order, and each float
    /// has 64 bits.
    pub fn encode(&self, out: &mut Vec<u8>) {
        match self {
            Value::Int(number) => match u64::try_from(*number) {
                Ok(number) => head(0, number, out),
                Err(_) => head(1, u64::try_from(-1 - *number).unwrap_or(u64::MAX), out),
            },
            Value::Bytes(bytes) => {
                head(2, bytes.len() as u64, out);
                out.extend(bytes);
            }
            Value::Text(text) => {
                head(3, text.len() as u64, out);
                out.extend(text.as_bytes());
            }
            Value::Array(items) => {
                head(4, items.len() as u64, out);
                for item in items {
                    item.encode(out);
                }
            }
            Value::Map(entries) => {
                head(5, entries.len() as u64, out);
                for (key, value) in entries {
                    key.encode(out);
                    value.encode(out);
                }
            }
            Value::Tag(tag, value) => {
                head(6, *tag, out);
                value.encode(out);
            }
            Value::Bool(false) => out.push(0xF4),
            Value::Bool(true) => out.push(0xF5),
            Value::Null => out.push(0xF6),
            Value::Simple(number) => head(7, u64::from(*number), out),
            Value::Float(number) => {
                out.push(0xFB);
                out.extend(number.to_be_bytes());
            }
        }
    }

    /// The bytes that [`Value::encode`] writes.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::new();
        self.encode(&mut out);
        out
    }
}

impl From<&str> for Value {
    fn from(text: &str) -> Value {
        Value::Text(copy(text))
    }
}

fn head(kind: u8, number: u64, out: &mut Vec<u8>) {
    let kind = kind << 5;
    let bytes = number.to_be_bytes();
    let (code, len) = match number {
        0..=23 => {
            out.push(kind | bytes[7]);
            return;
        }
        24..=0xFF => (24, 1),
        0x100..=0xFFFF => (25, 2),
        0x1_0000..=0xFFFF_FFFF => (26, 4),
        _ => (27, 8),
    };
    out.push(kind | code);
    out.extend(&bytes[8 - len..]);
}

/// Reads one value from `bytes`. White space or other bytes after the value
/// are not an error, because some writers fill a box with zeros.
///
/// # Errors
///
/// [`Failure::Malformed`] for data that is not CBOR or that has a map with two
/// equal keys, and [`Failure::Limit`] for data that passes [`MAX_DEPTH`] or
/// that has too many values for one run.
pub fn parse(bytes: &[u8]) -> Result<Value, Failure> {
    parse_with(bytes, &Work::default())
}

pub(super) fn parse_with(bytes: &[u8], work: &Work) -> Result<Value, Failure> {
    let mut reader = Reader { rest: bytes, work };
    let value = reader.value(0)?;
    is_padding(reader.rest)
        .then_some(value)
        .ok_or(Failure::Malformed)
}

pub(super) fn parse_whole(bytes: &[u8], work: &Work) -> Result<Value, Failure> {
    let mut reader = Reader { rest: bytes, work };
    let value = reader.value(0)?;
    let is_whole = reader.rest.is_empty();
    is_whole.then_some(value).ok_or(Failure::Malformed)
}

/// Two programs can read different values from a map with two equal keys, so
/// such a map is not valid (RFC 8949, section 5.6).
///
/// `encoded` is the number of bytes of the keys that are not strings.
fn has_equal_keys(
    entries: &[(Value, Value)],
    encoded: usize,
    work: &Work,
) -> Result<bool, Failure> {
    /// The measured fuel to get the start of a key.
    const UNITS_PER_START: u64 = 450;
    /// The measured fuel to compare the starts of two keys.
    const UNITS_PER_COMPARISON: u64 = 110;
    let Some(rounds) = entries.len().checked_ilog2().filter(|rounds| *rounds > 0) else {
        return Ok(false);
    };
    let units = entries.len() as u64 * UNITS_PER_START;
    check_fuel(units + encoded as u64 * UNITS_PER_ENCODED_BYTE)?;
    let keys = entries.iter().map(|(key, _)| {
        let (kind, bytes) = match key {
            Value::Text(text) => (3, Cow::Borrowed(text.as_bytes())),
            Value::Bytes(bytes) => (2, Cow::Borrowed(bytes.as_slice())),
            // One key can have two encodings. This is the shortest one.
            key => (0, Cow::Owned(key.to_bytes())),
        };
        let start = bytes.iter().take(8);
        let start = start.fold(0, |start, byte| start << 8 | u64::from(*byte));
        ((start, bytes.len(), kind), bytes)
    });
    let mut keys: Vec<_> = keys.collect();
    let bytes = keys.iter().map(|(_, key)| key.len()).sum::<usize>();
    let rounds = u64::from(rounds) + 1;
    work.spend(keys.len(), rounds * UNITS_PER_KEY)?;
    work.spend(bytes, rounds * UNITS_PER_KEY_BYTE)?;
    // The start and the length of a key are different from those of most keys,
    // and to compare them uses much less fuel.
    let mean = bytes.div_ceil(keys.len()) as u64;
    let units = UNITS_PER_COMPARISON + mean * UNITS_PER_KEY_BYTE;
    sort_by(&mut keys, units, |(a, first), (b, second)| {
        a.cmp(b).then_with(|| compare(first, second))
    });
    check_fuel(keys.len() as u64 * units)?;
    Ok(keys.windows(2).any(|pair| pair.first() == pair.get(1)))
}

struct Reader<'b> {
    rest: &'b [u8],
    work: &'b Work,
}

enum Len {
    Known(u64),
    UntilBreak,
}

impl Reader<'_> {
    fn take(&mut self, len: u64) -> Result<&[u8], Failure> {
        let len = usize::try_from(len).map_err(|_| Failure::Malformed)?;
        let (taken, rest) = self.rest.split_at_checked(len).ok_or(Failure::Malformed)?;
        self.rest = rest;
        Ok(taken)
    }

    fn number(&mut self, len: u64) -> Result<u64, Failure> {
        let bytes = self.take(len)?.iter();
        Ok(bytes.fold(0, |number, byte| number << 8 | u64::from(*byte)))
    }

    fn head(&mut self) -> Result<(u8, u8, Len), Failure> {
        self.work.spend(1, UNITS_PER_VALUE)?;
        let byte = self.number(1)? as u8;
        let (kind, code) = (byte >> 5, byte & 0x1F);
        let len = match code {
            0..=23 => Len::Known(code.into()),
            24..=27 => Len::Known(self.number(1 << (code - 24))?),
            31 if matches!(kind, 2..=5) => Len::UntilBreak,
            _ => return Err(Failure::Malformed),
        };
        Ok((kind, code, len))
    }

    fn is_end(&mut self) -> bool {
        match self.rest.split_first() {
            Some((0xFF, rest)) => {
                self.rest = rest;
                true
            }
            _ => false,
        }
    }

    fn string(&mut self, kind: u8, len: Len) -> Result<Vec<u8>, Failure> {
        self.work.spend(1, UNITS_PER_STRING)?;
        let mut bytes = Vec::new();
        let mut add = |part: &[u8]| {
            let has_room = has_room(bytes.try_reserve(part.len()));
            has_room.then(|| bytes.extend(part)).ok_or(Failure::Limit)
        };
        match len {
            Len::Known(len) => add(self.take(len)?)?,
            Len::UntilBreak => {
                while !self.is_end() {
                    match self.head()? {
                        (part, _, Len::Known(len)) if part == kind => add(self.take(len)?)?,
                        _ => return Err(Failure::Malformed),
                    }
                }
            }
        }
        Ok(bytes)
    }

    fn list(
        &mut self,
        len: Len,
        item: &mut dyn FnMut(&mut Self) -> Result<(), Failure>,
    ) -> Result<(), Failure> {
        match len {
            Len::Known(len) => (0..len).try_for_each(|_| item(self)),
            Len::UntilBreak => {
                while !self.is_end() {
                    item(self)?;
                }
                Ok(())
            }
        }
    }

    fn value(&mut self, depth: usize) -> Result<Value, Failure> {
        if depth > MAX_DEPTH {
            return Err(Failure::Limit);
        }
        let (kind, code, len) = self.head()?;
        Ok(match (kind, len) {
            (0, Len::Known(number)) => Value::Int(number.into()),
            (1, Len::Known(number)) => Value::Int(-1 - i128::from(number)),
            (2, len) => Value::Bytes(self.string(2, len)?),
            (3, len) => {
                let bytes = self.string(3, len)?;
                self.work.spend(bytes.len(), UNITS_PER_TEXT_BYTE)?;
                let text = String::from_utf8(bytes);
                Value::Text(text.map_err(|_| Failure::Malformed)?)
            }
            (4, len) => {
                self.work.spend(1, UNITS_PER_LIST)?;
                // After a failure the run ends, so it uses no fuel to release the values.
                let mut items = Kept::new(Vec::new());
                self.list(len, &mut |reader| {
                    push(&mut items, reader.value(depth + 1)?)
                })?;
                Value::Array(Kept::into_inner(items))
            }
            (5, len) => {
                self.work.spend(1, UNITS_PER_LIST)?;
                let mut entries = Kept::new(Vec::new());
                let mut encoded = 0;
                self.list(len, &mut |reader| {
                    let before = reader.rest.len();
                    let key = reader.value(depth + 1)?;
                    if !matches!(key, Value::Text(_) | Value::Bytes(_)) {
                        let bytes = before - reader.rest.len();
                        reader.work.spend(bytes, UNITS_PER_ENCODED_BYTE)?;
                        encoded += bytes;
                    }
                    push(&mut entries, (key, reader.value(depth + 1)?))
                })?;
                if has_equal_keys(&entries, encoded, self.work)? {
                    return Err(Failure::Malformed);
                }
                Value::Map(Kept::into_inner(entries))
            }
            (6, Len::Known(tag)) => {
                self.work.spend(1, UNITS_PER_TAG)?;
                Value::Tag(tag, Box::new(self.value(depth + 1)?))
            }
            (7, Len::Known(number)) => match code {
                20 => Value::Bool(false),
                21 => Value::Bool(true),
                25 => {
                    self.work.spend(1, UNITS_PER_HALF_FLOAT)?;
                    Value::Float(half(number as u16))
                }
                26 => Value::Float(f32::from_bits(number as u32).into()),
                27 => Value::Float(f64::from_bits(number)),
                22 => Value::Null,
                // A smaller number has only the form with one byte.
                24 => match u8::try_from(number) {
                    Ok(number @ 32..) => Value::Simple(number),
                    _ => return Err(Failure::Malformed),
                },
                code => Value::Simple(code),
            },
            _ => return Err(Failure::Malformed),
        })
    }
}

/// Reads a half-precision number (RFC 8949, appendix D).
fn half(bits: u16) -> f64 {
    let exponent = i32::from(bits >> 10 & 0x1F);
    let fraction = f64::from(bits & 0x3FF);
    let size = match exponent {
        0 => fraction * 2f64.powi(-24),
        31 if fraction == 0.0 => f64::INFINITY,
        31 => f64::NAN,
        _ => (fraction + 1024.0) * 2f64.powi(exponent - 25),
    };
    if bits & 0x8000 == 0 { size } else { -size }
}
