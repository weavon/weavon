use std::fmt;
use std::ops::Range;

#[cfg(test)]
mod exhaustive;
#[cfg(kani)]
mod proofs;
#[cfg(any(test, kani))]
mod spec;

/// The place of the `/Contents` value of a signature in the file, from its
/// `<` to the byte after its `>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ContentsSpan {
    start: u64,
    end: u64,
}

impl ContentsSpan {
    /// Returns the span of the hexadecimal string that starts at `start`
    /// and holds `text`, or `None` when `text` is not `<`, an even number
    /// of hexadecimal digits and `>`.
    pub fn of_hex_string(start: u64, text: &[u8]) -> Option<Self> {
        let digits = text.strip_prefix(b"<")?.strip_suffix(b">")?;
        if digits.len() % 2 != 0 || !digits.iter().all(u8::is_ascii_hexdigit) {
            return None;
        }
        Some(ContentsSpan {
            start,
            end: start.checked_add(text.len() as u64)?,
        })
    }

    /// Returns the offset of the `<`.
    pub fn start(self) -> u64 {
        self.start
    }

    /// Returns the offset after the `>`.
    pub fn end(self) -> u64 {
        self.end
    }
}

/// A `/ByteRange` that signs each byte from the start of the file to
/// [`ValidByteRange::signed_end`], other than the `/Contents` value.
///
/// The type holds the one gap and the end, so two ranges that overlap, that
/// leave a second gap or that go past the file have no value of this type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ValidByteRange {
    contents: ContentsSpan,
    signed_end: u64,
}

impl ValidByteRange {
    /// Checks the four numbers of a `/ByteRange` against the length of the
    /// file and the place of the `/Contents` value.
    ///
    /// # Errors
    ///
    /// The first [`ByteRangeError`] that the numbers have.
    pub fn new(
        numbers: [i64; 4],
        file_len: u64,
        contents: ContentsSpan,
    ) -> Result<Self, ByteRangeError> {
        let number = |at: usize| u64::try_from(numbers[at]).map_err(|_| ByteRangeError::Negative);
        let (first, first_len) = (number(0)?, number(1)?);
        let (second, second_len) = (number(2)?, number(3)?);
        let signed_end = second
            .checked_add(second_len)
            .ok_or(ByteRangeError::PastEnd)?;
        if first != 0 {
            return Err(ByteRangeError::NotFromStart);
        }
        if first_len == 0 || second_len == 0 {
            return Err(ByteRangeError::EmptyRange);
        }
        if second <= first_len {
            return Err(ByteRangeError::NoGap);
        }
        if signed_end > file_len {
            return Err(ByteRangeError::PastEnd);
        }
        if (first_len, second) != (contents.start, contents.end) {
            return Err(ByteRangeError::GapIsNotContents);
        }
        Ok(ValidByteRange {
            contents,
            signed_end,
        })
    }

    /// Returns the two signed ranges.
    pub fn ranges(self) -> [Range<u64>; 2] {
        [0..self.contents.start, self.contents.end..self.signed_end]
    }

    /// Returns the four numbers of the `/ByteRange` array.
    pub fn numbers(self) -> [u64; 4] {
        [
            0,
            self.contents.start,
            self.contents.end,
            self.signed_end - self.contents.end,
        ]
    }

    /// Returns the place of the `/Contents` value, which is the only part
    /// before [`ValidByteRange::signed_end`] that the signature leaves out.
    pub fn contents(self) -> ContentsSpan {
        self.contents
    }

    /// Returns the end of the signed bytes. The bytes of the file from here
    /// on came after the signature.
    pub fn signed_end(self) -> u64 {
        self.signed_end
    }
}

/// Why the numbers of a `/ByteRange` do not sign the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ByteRangeError {
    /// The value is not an array of four integers.
    NotFourIntegers,
    /// A number is below 0.
    Negative,
    /// The first range does not start at the first byte of the file.
    NotFromStart,
    /// A range has no byte.
    EmptyRange,
    /// The ranges overlap or touch, so no gap is left for `/Contents`.
    NoGap,
    /// The last range ends after the last byte of the file.
    PastEnd,
    /// The gap between the ranges is not the `/Contents` value of the
    /// signature.
    GapIsNotContents,
}

impl fmt::Display for ByteRangeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            ByteRangeError::NotFourIntegers => "/ByteRange is not an array of four integers",
            ByteRangeError::Negative => "/ByteRange has a negative number",
            ByteRangeError::NotFromStart => "/ByteRange does not start at the first byte",
            ByteRangeError::EmptyRange => "/ByteRange has an empty range",
            ByteRangeError::NoGap => "/ByteRange leaves no gap for /Contents",
            ByteRangeError::PastEnd => "/ByteRange ends after the file",
            ByteRangeError::GapIsNotContents => "the gap of /ByteRange is not the /Contents value",
        })
    }
}

impl std::error::Error for ByteRangeError {}
