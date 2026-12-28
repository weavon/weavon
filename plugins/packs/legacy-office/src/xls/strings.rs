use weavon_plugin_kit::doc::copy;
use weavon_plugin_kit::work::{Kept, check_fuel, push};
use weavon_plugin_sdk::{Failure, fueled};

use crate::bytes::{index, u32_at, units};
use crate::charset::utf16;

const HIGH_BYTE: u8 = 0x01;
const PHONETIC: u8 = 0x04;
const RICH: u8 = 0x08;
const FORMAT_RUN: usize = 4;
const MAX_SHARED_STRINGS: usize = 2 << 20;

pub(super) struct Text<'p, 'a> {
    rest: &'a [u8],
    parts: std::slice::Iter<'p, &'a [u8]>,
}

impl<'p, 'a> Text<'p, 'a> {
    pub(super) fn new(parts: &'p [&'a [u8]]) -> Self {
        let mut parts = parts.iter();
        Text {
            rest: parts.next().copied().unwrap_or_default(),
            parts,
        }
    }

    fn is_at_end(&self) -> bool {
        self.rest.is_empty() && fueled(self.parts.as_slice()).all(|part| part.is_empty())
    }

    fn next_part(&mut self) -> Result<(), Failure> {
        check_fuel(0)?;
        self.rest = self.parts.next().ok_or(Failure::Malformed)?;
        Ok(())
    }

    /// Reads a field of `N` bytes. A field never continues in the next part,
    /// but it can start there.
    fn field<const N: usize>(&mut self) -> Result<[u8; N], Failure> {
        while self.rest.is_empty() {
            self.next_part()?;
        }
        let (field, rest) = self.rest.split_first_chunk().ok_or(Failure::Malformed)?;
        self.rest = rest;
        Ok(*field)
    }

    pub(super) fn skip(mut self, len: usize) -> Result<Self, Failure> {
        self.advance(len)?;
        Ok(self)
    }

    fn advance(&mut self, mut len: usize) -> Result<(), Failure> {
        while len > self.rest.len() {
            len -= self.rest.len();
            self.next_part()?;
        }
        self.rest = self.rest.get(len..).unwrap_or_default();
        Ok(())
    }

    /// Reads `count` characters. When the characters continue in the next
    /// part, its first byte tells whether the rest has a high byte.
    fn characters(&mut self, count: usize, mut flags: u8) -> Result<String, Failure> {
        /// The measured fuel to copy a character and to decode it.
        const UNITS_PER_CHARACTER: u64 = 80;
        let mut decoded: Vec<u16> = Vec::new();
        let mut left = count;
        loop {
            let width = 1 + usize::from(flags & HIGH_BYTE);
            let taken = left.min(self.rest.len() / width);
            check_fuel(taken as u64 * UNITS_PER_CHARACTER)?;
            let (bytes, rest) = self.rest.split_at(taken * width);
            if width == 1 {
                if taken == count
                    && bytes.is_ascii()
                    && let Ok(text) = str::from_utf8(bytes)
                {
                    self.rest = rest;
                    return Ok(copy(text));
                }
                decoded.extend(bytes.iter().copied().map(u16::from));
            } else {
                decoded.extend(units(bytes));
            }
            self.rest = rest;
            left -= taken;
            if left == 0 {
                return Ok(utf16(decoded.into_iter()));
            }
            if !self.rest.is_empty() {
                return Err(Failure::Malformed);
            }
            self.next_part()?;
            [flags] = self.field()?;
        }
    }

    /// Reads a `ShortXLUnicodeString`.
    pub(super) fn short_unicode(mut self) -> Result<String, Failure> {
        let [count, flags] = self.field()?;
        self.characters(count.into(), flags)
    }

    /// Reads an `XLUnicodeString`.
    pub(super) fn unicode(mut self) -> Result<String, Failure> {
        let [low, high, flags] = self.field()?;
        let count = u16::from_le_bytes([low, high]).into();
        self.characters(count, flags)
    }

    /// Reads an `XLUnicodeRichExtendedString`, without its format runs and
    /// its phonetic text.
    fn rich(&mut self) -> Result<String, Failure> {
        let [low, high, flags] = self.field()?;
        let runs = if flags & RICH == 0 {
            0
        } else {
            u16::from_le_bytes(self.field()?).into()
        };
        let phonetic = if flags & PHONETIC == 0 {
            0
        } else {
            index(u32::from_le_bytes(self.field()?))
        };
        let count = u16::from_le_bytes([low, high]).into();
        let text = self.characters(count, flags)?;
        self.advance(runs * FORMAT_RUN)?;
        self.advance(phonetic)?;
        Ok(text)
    }
}

/// Reads the shared string table from the parts of an `SST` record. Some
/// programs write a count that is larger than the number of strings, so the
/// table also ends at the end of the parts.
pub(super) fn shared(parts: &[&[u8]]) -> Result<Kept<Vec<Box<str>>>, Failure> {
    let count = parts.first().and_then(|first| u32_at(first, 4));
    let count = index(count.ok_or(Failure::Malformed)?);
    let mut text = Text::new(parts).skip(8)?;
    let mut strings = Kept::<Vec<_>>::default();
    while strings.len() < count && !text.is_at_end() {
        if strings.len() == MAX_SHARED_STRINGS {
            return Err(Failure::Limit);
        }
        push(&mut strings, text.rich()?.into_boxed_str())?;
    }
    Ok(strings)
}
