//! Values of ASN.1 in the Distinguished Encoding Rules (DER, X.690). DER has
//! only one encoding of a value.

use weavon_plugin_kit::work::Work;
use weavon_plugin_sdk::Failure;

use super::time::{self, Time};

pub(super) const BOOLEAN: u8 = 0x01;
pub(super) const INTEGER: u8 = 0x02;
pub(super) const BIT_STRING: u8 = 0x03;
pub(super) const OCTET_STRING: u8 = 0x04;
pub(super) const NULL: u8 = 0x05;
pub(super) const OBJECT_IDENTIFIER: u8 = 0x06;
pub(super) const ENUMERATED: u8 = 0x0A;
pub(super) const UTF8_STRING: u8 = 0x0C;
const NUMERIC_STRING: u8 = 0x12;
const PRINTABLE_STRING: u8 = 0x13;
const TELETEX_STRING: u8 = 0x14;
pub(super) const IA5_STRING: u8 = 0x16;
pub(super) const UTC_TIME: u8 = 0x17;
pub(super) const GENERALIZED_TIME: u8 = 0x18;
const VISIBLE_STRING: u8 = 0x1A;
const GENERAL_STRING: u8 = 0x1B;
const UNIVERSAL_STRING: u8 = 0x1C;
const BMP_STRING: u8 = 0x1E;
pub(super) const SEQUENCE: u8 = 0x30;
pub(super) const SET: u8 = 0x31;

/// The largest number of levels of values in [`Elements::any`].
const MAX_DEPTH: usize = 32;
/// The most bytes of a value with no values in it, of a name, and of the value of
/// an extension. The keys and signatures of the post-quantum algorithm ML-DSA-87
/// (FIPS 204) and of RSA with 16,384 bits are shorter.
pub(super) const MAX_VALUE: usize = 8 << 10;
/// The measured fuel to read a value and to check a short content.
const UNITS_PER_VALUE: u64 = 280;

#[derive(Clone, Copy)]
pub(super) struct Element<'b> {
    pub(super) tag: u8,
    pub(super) content: &'b [u8],
}

impl Element<'_> {
    /// Tells whether the value has a type of text.
    pub(super) fn is_text(self) -> bool {
        matches!(
            self.tag,
            UTF8_STRING
                | NUMERIC_STRING
                | PRINTABLE_STRING
                | VISIBLE_STRING
                | IA5_STRING
                | TELETEX_STRING
                | GENERAL_STRING
                | BMP_STRING
                | UNIVERSAL_STRING
        )
    }

    pub(super) fn text(self) -> Option<String> {
        let mut text = String::with_capacity(self.content.len());
        self.each_letter(|letter| text.push(letter))?;
        Some(text)
    }

    fn each_letter(self, mut visit: impl FnMut(char)) -> Option<()> {
        let mut visit = |letter: char| (!letter.is_control()).then(|| visit(letter));
        let content = self.content;
        match self.tag {
            UTF8_STRING => std::str::from_utf8(content)
                .ok()?
                .chars()
                .try_for_each(visit),
            // Some programs write ISO 8859-1 as a `TeletexString` (RFC 5280, section 8).
            NUMERIC_STRING | PRINTABLE_STRING | VISIBLE_STRING | IA5_STRING | TELETEX_STRING
            | GENERAL_STRING => content.iter().try_for_each(|&byte| visit(byte.into())),
            BMP_STRING => {
                let letters = characters(content)?.iter().copied();
                letters
                    .map(u16::from_be_bytes)
                    .try_for_each(|letter| visit(char::from_u32(letter.into())?))
            }
            UNIVERSAL_STRING => {
                let letters = characters(content)?.iter().copied();
                letters
                    .map(u32::from_be_bytes)
                    .try_for_each(|letter| visit(char::from_u32(letter)?))
            }
            _ => None,
        }
    }

    /// Reads a time of a certificate (RFC 5280, section 4.1.2.5).
    pub(super) fn date(self) -> Option<Time> {
        let digits = self.content.strip_suffix(b"Z")?;
        match self.tag {
            UTC_TIME => Time::parse_short(digits),
            GENERALIZED_TIME => Time::parse(digits),
            _ => None,
        }
    }

    /// Reads a time that can have a fraction of a second. The fraction does not
    /// end with a zero (X.690, section 11.7.3).
    pub(super) fn time(self) -> Option<Time> {
        let text = std::str::from_utf8(self.content).ok()?.strip_suffix('Z')?;
        let digits = time::without_fraction(text)?;
        if digits.len() < text.len() && text.ends_with('0') {
            return None;
        }
        let time = Time::parse(digits.as_bytes());
        time.filter(|_| self.tag == GENERALIZED_TIME)
    }

    /// The type of a value with a context tag is not known.
    fn is_valid(self) -> bool {
        const CONTEXT: std::ops::RangeInclusive<u8> = 0x80..=0x9E;
        let content = self.content;
        if content.len() > MAX_VALUE {
            return false;
        }
        match self.tag {
            BOOLEAN => matches!(content, [0 | 0xFF]),
            INTEGER | ENUMERATED => is_integer(content),
            BIT_STRING => is_bits(content),
            NULL => content.is_empty(),
            OBJECT_IDENTIFIER => is_object_identifier(content),
            NUMERIC_STRING => content.iter().all(|&byte| is_numeric(byte)),
            PRINTABLE_STRING => content.iter().all(|&byte| is_printable(byte)),
            VISIBLE_STRING => content.iter().all(|byte| matches!(byte, b' '..=b'~')),
            IA5_STRING => content.is_ascii() && self.each_letter(|_| {}).is_some(),
            UTC_TIME => self.date().is_some(),
            GENERALIZED_TIME => self.time().is_some(),
            UTF8_STRING | TELETEX_STRING | GENERAL_STRING | BMP_STRING | UNIVERSAL_STRING => {
                self.each_letter(|_| {}).is_some()
            }
            OCTET_STRING => true,
            tag => CONTEXT.contains(&tag),
        }
    }

    /// The measured fuel to check the content.
    fn units(self) -> u64 {
        let units_per_byte = match self.tag {
            UTC_TIME | GENERALIZED_TIME => 60,
            OBJECT_IDENTIFIER => 35,
            UTF8_STRING | NUMERIC_STRING | PRINTABLE_STRING | IA5_STRING | VISIBLE_STRING
            | TELETEX_STRING | GENERAL_STRING | BMP_STRING | UNIVERSAL_STRING => 30,
            _ => return UNITS_PER_VALUE,
        };
        UNITS_PER_VALUE + self.content.len() as u64 * units_per_byte
    }
}

/// The characters of each type of text are in X.680, section 41.
fn is_numeric(byte: u8) -> bool {
    byte == b' ' || byte.is_ascii_digit()
}

fn is_printable(byte: u8) -> bool {
    byte.is_ascii_alphanumeric()
        || matches!(
            byte,
            b' ' | b'\'' | b'(' | b')' | b'+' | b',' | b'-' | b'.' | b'/' | b':' | b'=' | b'?'
        )
}

fn characters<const N: usize>(content: &[u8]) -> Option<&[[u8; N]]> {
    let (characters, rest) = content.as_chunks();
    rest.is_empty().then_some(characters)
}

fn is_integer(content: &[u8]) -> bool {
    match content {
        [] | [0, 0..=0x7F, ..] | [0xFF, 0x80..=0xFF, ..] => false,
        [..] => true,
    }
}

fn is_bits(content: &[u8]) -> bool {
    match content {
        [0] => true,
        [unused @ 0..=7, .., last] => last.trailing_zeros() >= u32::from(*unused),
        _ => false,
    }
}

/// Each number of an identifier ends with a byte below 0x80, and does not start
/// with the byte 0x80.
fn is_object_identifier(content: &[u8]) -> bool {
    let mut is_start = true;
    let has_numbers = content.iter().all(|&byte| {
        let is_valid = !is_start || byte != 0x80;
        is_start = byte < 0x80;
        is_valid
    });
    has_numbers && is_start && !content.is_empty()
}

/// Gives [`Failure::Malformed`] when `is_valid` is false.
pub(super) fn check(is_valid: bool) -> Result<(), Failure> {
    is_valid.then_some(()).ok_or(Failure::Malformed)
}

/// Values that come one after the other. Each value takes its fuel from the
/// budget.
pub(super) struct Elements<'b> {
    bytes: &'b [u8],
    pub(super) work: &'b Work,
}

/// Reads `bytes` to their end.
pub(super) fn whole<'b, T>(
    bytes: &'b [u8],
    work: &'b Work,
    read: impl FnOnce(&mut Elements<'b>) -> Result<T, Failure>,
) -> Result<T, Failure> {
    let mut elements = Elements { bytes, work };
    let value = read(&mut elements)?;
    check(elements.is_empty())?;
    Ok(value)
}

impl<'b> Elements<'b> {
    fn split(&mut self) -> Option<Element<'b>> {
        const LONG_TAG: u8 = 0x1F;
        let [tag, first, rest @ ..] = self.bytes else {
            return None;
        };
        let (len, rest) = match first {
            0..=0x7F => (usize::from(*first), rest),
            0x81..=0x84 => {
                let (len, rest) = rest.split_at_checked(usize::from(first - 0x80))?;
                let is_shortest = len.first() != Some(&0) && !matches!(len, [0..=0x7F]);
                let len = len
                    .iter()
                    .fold(0u64, |len, byte| len << 8 | u64::from(*byte));
                (usize::try_from(len).ok().filter(|_| is_shortest)?, rest)
            }
            _ => return None,
        };
        let (content, rest) = rest.split_at_checked(len)?;
        self.bytes = rest;
        (tag & LONG_TAG != LONG_TAG).then_some(Element { tag: *tag, content })
    }

    pub(super) fn next(&mut self) -> Result<Element<'b>, Failure> {
        let element = self.split().ok_or(Failure::Malformed)?;
        self.work.spend(1, element.units())?;
        Ok(element)
    }

    pub(super) fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }

    pub(super) fn len(&self) -> usize {
        self.bytes.len()
    }

    pub(super) fn has(&self, tag: u8) -> bool {
        self.bytes.first() == Some(&tag)
    }

    /// Reads a value of any type, with the values in it.
    pub(super) fn any(&mut self) -> Result<Element<'b>, Failure> {
        self.any_with(MAX_DEPTH)
    }

    fn any_with(&mut self, depth: usize) -> Result<Element<'b>, Failure> {
        const CONTEXT_WITH_VALUES: std::ops::RangeInclusive<u8> = 0xA0..=0xBE;
        let element = self.next()?;
        if matches!(element.tag, SEQUENCE | SET) || CONTEXT_WITH_VALUES.contains(&element.tag) {
            let depth = depth.checked_sub(1).ok_or(Failure::Malformed)?;
            whole(element.content, self.work, |values| {
                values.each(|values| values.any_with(depth))
            })?;
        } else {
            check(element.is_valid())?;
        }
        Ok(element)
    }

    /// Reads the content of a value with the tag `tag`, and does not check it.
    pub(super) fn take(&mut self, tag: u8) -> Result<&'b [u8], Failure> {
        let element = self.next()?;
        check(element.tag == tag)?;
        Ok(element.content)
    }

    /// Reads a value with the tag `tag` that has no values in it.
    pub(super) fn plain(&mut self, tag: u8) -> Result<&'b [u8], Failure> {
        self.plain_as(tag, tag)
    }

    /// Reads a value of the type `tag` that has the tag `context` in the place of
    /// its own tag.
    pub(super) fn plain_as(&mut self, context: u8, tag: u8) -> Result<&'b [u8], Failure> {
        let content = self.take(context)?;
        check(Element { tag, content }.is_valid())?;
        Ok(content)
    }

    pub(super) fn inside<T>(
        &mut self,
        tag: u8,
        read: impl FnOnce(&mut Elements<'b>) -> Result<T, Failure>,
    ) -> Result<T, Failure> {
        whole(self.take(tag)?, self.work, read)
    }

    /// Reads the value that comes next when it has the tag `tag`.
    pub(super) fn optional<T>(
        &mut self,
        tag: u8,
        read: impl FnOnce(&mut Self) -> Result<T, Failure>,
    ) -> Result<(), Failure> {
        if self.has(tag) {
            read(self)?;
        }
        Ok(())
    }

    pub(super) fn optional_inside<T>(
        &mut self,
        tag: u8,
        read: impl FnOnce(&mut Elements<'b>) -> Result<T, Failure>,
    ) -> Result<(), Failure> {
        self.optional(tag, |fields| fields.inside(tag, read))
    }

    pub(super) fn optional_plain(&mut self, tag: u8) -> Result<(), Failure> {
        self.optional(tag, |fields| fields.plain(tag))
    }

    pub(super) fn optional_plain_as(&mut self, context: u8, tag: u8) -> Result<(), Failure> {
        self.optional(context, |fields| fields.plain_as(context, tag))
    }

    pub(super) fn each<T>(
        &mut self,
        mut read: impl FnMut(&mut Self) -> Result<T, Failure>,
    ) -> Result<(), Failure> {
        while !self.is_empty() {
            read(self)?;
        }
        Ok(())
    }

    pub(super) fn id(&mut self, id: &[u8]) -> Result<(), Failure> {
        check(self.take(OBJECT_IDENTIFIER)? == id)
    }

    pub(super) fn date(&mut self) -> Result<Time, Failure> {
        self.next()?.date().ok_or(Failure::Malformed)
    }

    pub(super) fn time(&mut self) -> Result<Time, Failure> {
        self.next()?.time().ok_or(Failure::Malformed)
    }
}

#[cfg(test)]
mod tests {
    use super::{BMP_STRING, Element};

    /// A `BMPString` has only characters of the basic multilingual plane (X.680,
    /// section 41.15).
    #[test]
    fn bmp_string_has_no_surrogate() {
        let text = |units: &[u16]| {
            let content: Vec<u8> = units.iter().flat_map(|unit| unit.to_be_bytes()).collect();
            let tag = BMP_STRING;
            let content = &content;
            Element { tag, content }.text()
        };
        let plane = [0x41, 0xD7FF, 0xE000, 0xFFFD];
        assert_eq!(text(&plane).as_deref(), Some("A\u{D7FF}\u{E000}\u{FFFD}"));
        let emoji: Vec<u16> = "\u{1F600}".encode_utf16().collect();
        for units in [&emoji[..], &[0xD83D], &[0x41, 0xDE00]] {
            assert_eq!(text(units), None, "{units:X?}");
        }
    }
}
