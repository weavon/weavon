use std::fmt;
use std::ops::Range;

/// One edit that replaces the input bytes in `range` with `bytes`. An empty
/// range inserts `bytes` before the input byte at `range.start`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Splice {
    /// The input bytes that the edit replaces.
    pub range: Range<usize>,
    /// The bytes that take the place of the range.
    pub bytes: Vec<u8>,
}

/// Edits of one input that do not overlap.
///
/// Two edits overlap when they share an input byte, or when one inserts
/// strictly inside the range of the other. Edits that touch at one position
/// do not overlap. At one position, an insertion comes before a replacement,
/// and insertions come in the order of [`Splices::push`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Splices {
    input_len: usize,
    splices: Vec<Splice>,
}

/// An error from [`Splices`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum SpliceError {
    /// The range is reversed or ends after the input.
    OutOfBounds {
        /// The range of the rejected splice.
        range: Range<usize>,
        /// The input length.
        len: usize,
    },
    /// The range overlaps the range of a splice that is already there.
    Overlap {
        /// The range of the rejected splice.
        range: Range<usize>,
        /// The range of the splice that is already there.
        existing: Range<usize>,
    },
    /// The input of [`Splices::apply`] does not have the length that
    /// [`Splices::new`] got.
    InputLength {
        /// The length that [`Splices::new`] got.
        expected: usize,
        /// The length of the input.
        actual: usize,
    },
}

impl fmt::Display for SpliceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SpliceError::OutOfBounds { range, len } => {
                f.write_str(cold!("the splice range "))?;
                fmt::Debug::fmt(range, f)?;
                f.write_str(cold!(" is not in an input of "))?;
                fmt::Display::fmt(len, f)?;
                f.write_str(" bytes")
            }
            SpliceError::Overlap { range, existing } => {
                f.write_str(cold!("the splice range "))?;
                fmt::Debug::fmt(range, f)?;
                f.write_str(cold!(" overlaps the splice range "))?;
                fmt::Debug::fmt(existing, f)
            }
            SpliceError::InputLength { expected, actual } => {
                f.write_str(cold!("the splices are for an input of "))?;
                fmt::Display::fmt(expected, f)?;
                f.write_str(" bytes, not ")?;
                fmt::Display::fmt(actual, f)?;
                f.write_str(" bytes")
            }
        }
    }
}

impl std::error::Error for SpliceError {}

impl Splices {
    /// Starts an empty set of edits for an input of `input_len` bytes.
    pub fn new(input_len: usize) -> Self {
        Self {
            input_len,
            splices: Vec::new(),
        }
    }

    /// Returns the number of edits.
    pub fn len(&self) -> usize {
        self.splices.len()
    }

    /// Returns `true` when there are no edits.
    pub fn is_empty(&self) -> bool {
        self.splices.is_empty()
    }

    /// Adds `splice`. Returns an error, and adds nothing, when its range is
    /// not in the input or overlaps an edit that is already there.
    pub fn push(&mut self, splice: Splice) -> Result<(), SpliceError> {
        let range = splice.range.clone();
        if range.start > range.end || range.end > self.input_len {
            return Err(SpliceError::OutOfBounds {
                range,
                len: self.input_len,
            });
        }
        let key = |range: &Range<usize>| (range.start, range.end);
        let at = self
            .splices
            .partition_point(|existing| key(&existing.range) <= key(&range));
        let neighbours = [at.checked_sub(1), Some(at)];
        if let Some(existing) = neighbours
            .into_iter()
            .flatten()
            .filter_map(|idx| self.splices.get(idx))
            .find(|existing| overlaps(&existing.range, &range))
        {
            return Err(SpliceError::Overlap {
                range,
                existing: existing.range.clone(),
            });
        }
        self.splices.insert(at, splice);
        Ok(())
    }

    /// Applies the edits to `input`. Each input byte outside the edit ranges
    /// goes to the output without a change.
    pub fn apply(self, input: &[u8]) -> Result<Vec<u8>, SpliceError> {
        if input.len() != self.input_len {
            return Err(SpliceError::InputLength {
                expected: self.input_len,
                actual: input.len(),
            });
        }
        let removed: usize = self.splices.iter().map(|splice| splice.range.len()).sum();
        let added: usize = self.splices.iter().map(|splice| splice.bytes.len()).sum();
        let mut out = Vec::with_capacity((input.len() - removed).saturating_add(added));
        let mut copied = 0;
        for splice in self.splices {
            out.extend_from_slice(input.get(copied..splice.range.start).unwrap_or_default());
            out.extend_from_slice(&splice.bytes);
            copied = splice.range.end;
        }
        out.extend_from_slice(input.get(copied..).unwrap_or_default());
        Ok(out)
    }
}

fn overlaps(a: &Range<usize>, b: &Range<usize>) -> bool {
    let inside = |at: usize, range: &Range<usize>| range.start < at && at < range.end;
    match (a.is_empty(), b.is_empty()) {
        (true, true) => false,
        (true, false) => inside(a.start, b),
        (false, true) => inside(b.start, a),
        (false, false) => a.start < b.end && b.start < a.end,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn splice(range: Range<usize>, bytes: &str) -> Splice {
        Splice {
            range,
            bytes: bytes.as_bytes().to_vec(),
        }
    }

    fn apply(input: &str, edits: &[Splice]) -> Result<String, SpliceError> {
        let mut splices = Splices::new(input.len());
        for edit in edits {
            splices.push(edit.clone())?;
        }
        let out = splices.apply(input.as_bytes())?;
        Ok(String::from_utf8(out).unwrap())
    }

    #[test]
    fn no_splices_copy_the_input() {
        assert_eq!(apply("<a>text</a>", &[]).unwrap(), "<a>text</a>");
        assert_eq!(apply("", &[]).unwrap(), "");
        assert!(Splices::new(3).is_empty());
    }

    #[test]
    fn splices_replace_delete_and_insert_in_input_order() {
        let edits = [
            splice(8..9, "!"),
            splice(0..1, "J"),
            splice(4..5, ""),
            splice(6..6, "<"),
        ];
        assert_eq!(apply("hello, world", &edits).unwrap(), "Jell,< w!rld");
    }

    #[test]
    fn adjacent_splices_and_insertions_at_one_position_keep_a_fixed_order() {
        let input = "abcdef";
        let edits = [
            splice(2..4, "X"),
            splice(4..6, "Y"),
            splice(2..2, "1"),
            splice(4..4, "2"),
            splice(2..2, "3"),
            splice(6..6, "end"),
        ];
        assert_eq!(apply(input, &edits).unwrap(), "ab13X2Yend");
        let mut reversed = edits.clone();
        reversed.swap(2, 4);
        assert_eq!(apply(input, &reversed).unwrap(), "ab31X2Yend");
        reversed.reverse();
        let mut splices = Splices::new(input.len());
        for edit in reversed {
            splices.push(edit).unwrap();
        }
        assert_eq!(splices.len(), 6);
        assert_eq!(splices.apply(input.as_bytes()).unwrap(), b"ab13X2Yend");
    }

    #[test]
    fn overlapping_splices_are_rejected_and_not_added() {
        let mut splices = Splices::new(10);
        splices.push(splice(2..5, "x")).unwrap();
        splices.push(splice(7..7, "y")).unwrap();
        for (range, existing) in [
            (4..6, 2..5),
            (0..3, 2..5),
            (2..5, 2..5),
            (3..3, 2..5),
            (3..4, 2..5),
            (6..8, 7..7),
            (0..10, 2..5),
        ] {
            assert_eq!(
                splices.push(splice(range.clone(), "z")),
                Err(SpliceError::Overlap { range, existing })
            );
        }
        splices.push(splice(5..7, "w")).unwrap();
        assert_eq!(splices.len(), 3);
        assert_eq!(splices.apply(b"0123456789").unwrap(), b"01xwy789");
    }

    #[test]
    fn out_of_bounds_and_reversed_ranges_are_rejected() {
        let mut splices = Splices::new(4);
        let reversed = Range { start: 3, end: 2 };
        for range in [3..5, 5..5, reversed] {
            assert_eq!(
                splices.push(splice(range.clone(), "")),
                Err(SpliceError::OutOfBounds { range, len: 4 })
            );
        }
        splices.push(splice(4..4, "end")).unwrap();
        assert_eq!(
            splices.clone().apply(b"abc"),
            Err(SpliceError::InputLength {
                expected: 4,
                actual: 3
            })
        );
        assert_eq!(splices.apply(b"abcd").unwrap(), b"abcdend");
    }

    #[test]
    fn splices_on_character_boundaries_keep_utf8_text_valid() {
        let input = "naïve 日本語";
        let start = input.find('ï').unwrap();
        let edits = [
            splice(start..start + 'ï'.len_utf8(), "i"),
            splice(input.len() - '語'.len_utf8()..input.len(), "人"),
            splice(input.len()..input.len(), "。"),
        ];
        assert_eq!(apply(input, &edits).unwrap(), "naive 日本人。");
    }
}
