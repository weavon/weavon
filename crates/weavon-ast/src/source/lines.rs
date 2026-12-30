use crate::slicing::SliceExt as _;
use std::ops::Range;

/// A position in a text. Both numbers start at 1. The column counts Unicode
/// scalar values (characters), not bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct LineCol {
    /// The line number.
    pub line: u32,
    /// The column number.
    pub col: u32,
}

/// A position for the Language Server Protocol: both numbers start at 0,
/// and the column counts UTF-16 code units or UTF-8 bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct LspPosition {
    /// The line number, from 0.
    pub line: u32,
    /// The column, from 0.
    pub character: u32,
}

/// The unit of an [`LspPosition`] column.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ColumnUnit {
    /// UTF-8 bytes.
    Utf8,
    /// UTF-16 code units (the LSP default).
    Utf16,
}

/// The start offset of each line of a text, for fast position lookups.
///
/// A line ends after `\n`. A `\r` before the `\n` stays in the line, and
/// [`LineIndex::line_range`] does not include it. A lookup finds the line
/// with a binary search in `O(log lines)` time, then counts fewer than 1,024
/// bytes of that line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineIndex {
    /// The byte offset of the start of each line. The first entry is 0.
    starts: Vec<u32>,
    marks: Vec<ColumnMark>,
    /// The length of the text in bytes.
    len: u32,
}

const MARK_BYTES: usize = 1 << 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ColumnMark {
    offset: u32,
    chars: u32,
    utf16: u32,
}

/// Each byte that is not a UTF-8 continuation byte starts a character.
fn chars_in(bytes: &[u8]) -> usize {
    bytes.iter().filter(|&&byte| byte & 0xC0 != 0x80).count()
}

/// A UTF-8 lead byte of 0xF0 or more starts a character above U+FFFF, which
/// UTF-16 encodes as a surrogate pair.
fn utf16_in(bytes: &[u8]) -> usize {
    chars_in(bytes) + bytes.iter().filter(|&&byte| byte >= 0xF0).count()
}

fn replace_slice<T: Copy>(vec: &mut Vec<T>, range: Range<usize>, items: &[T]) {
    let old_len = range.end - range.start;
    let new_len = items.len();
    let tail = vec.len() - range.end;
    if new_len > old_len {
        let extra = new_len - old_len;
        vec.resize(vec.len() + extra, items[0]);
        vec.copy_within(range.end..range.end + tail, range.start + new_len);
    } else if new_len < old_len {
        vec.copy_within(range.end..range.end + tail, range.start + new_len);
        vec.truncate(vec.len() - (old_len - new_len));
    }
    vec[range.start..range.start + new_len].copy_from_slice(items);
}

fn marks(bytes: &[u8], starts: &[u32]) -> Vec<ColumnMark> {
    let ends = starts.iter().skip(1).map(|&next| next as usize);
    let mut marks = Vec::new();
    for (start, end) in starts
        .iter()
        .map(|&start| start as usize)
        .zip(ends.chain([bytes.len()]))
    {
        let (mut chars, mut utf16) = (0, 0);
        let line = bytes.get(start..end).unwrap_or_default();
        for (index, part) in line.as_chunks::<MARK_BYTES>().0.iter().enumerate() {
            chars += chars_in(part);
            utf16 += utf16_in(part);
            marks.push(ColumnMark {
                offset: (start + (index + 1) * MARK_BYTES) as u32,
                chars: chars as u32,
                utf16: utf16 as u32,
            });
        }
    }
    marks
}

impl Default for LineIndex {
    fn default() -> Self {
        Self::new("")
    }
}

impl LineIndex {
    /// Indexes a text. A text longer than `u32::MAX` bytes is indexed up to
    /// that offset.
    pub fn new(text: &str) -> Self {
        let max_len = text.len().min(u32::MAX as usize);
        let len = max_len as u32;
        let bytes = &text.as_bytes()[..max_len];
        let mut starts = vec![0u32];

        const MASK7F: u64 = 0x7F7F_7F7F_7F7F_7F7F;
        const HI: u64 = 0x8080_8080_8080_8080;
        const NL: u64 = 0x0A0A_0A0A_0A0A_0A0A;

        #[inline(always)]
        fn nl_mask(bytes: &[u8], i: usize) -> u64 {
            let word = u64::from_ne_bytes([
                bytes[i],
                bytes[i + 1],
                bytes[i + 2],
                bytes[i + 3],
                bytes[i + 4],
                bytes[i + 5],
                bytes[i + 6],
                bytes[i + 7],
            ]);
            let x = word ^ NL;
            !(((x & MASK7F) + MASK7F) | x) & HI
        }

        #[inline]
        fn push_mask(starts: &mut Vec<u32>, mut mask: u64, base: usize, max_len: usize) {
            if starts.len() == 1 && max_len >= 512 {
                starts.reserve((max_len - base) / 40);
            }
            while mask != 0 {
                #[cfg(target_endian = "little")]
                let lane = (mask.trailing_zeros() as usize) >> 3;
                #[cfg(target_endian = "big")]
                let lane = (mask.leading_zeros() as usize) >> 3;
                if let Ok(next) = u32::try_from(base + lane + 1) {
                    starts.push(next);
                }
                #[cfg(target_endian = "little")]
                {
                    mask &= mask - 1;
                }
                #[cfg(target_endian = "big")]
                {
                    mask ^= 1u64 << (63 - (mask.leading_zeros() as usize));
                }
            }
        }

        let mut i = 0usize;
        while i + 16 <= max_len {
            let m0 = nl_mask(bytes, i);
            let m1 = nl_mask(bytes, i + 8);
            if (m0 | m1) != 0 {
                if m0 != 0 {
                    push_mask(&mut starts, m0, i, max_len);
                }
                if m1 != 0 {
                    push_mask(&mut starts, m1, i + 8, max_len);
                }
            }
            i += 16;
        }
        while i + 8 <= max_len {
            let m = nl_mask(bytes, i);
            if m != 0 {
                push_mask(&mut starts, m, i, max_len);
            }
            i += 8;
        }
        while i < max_len {
            if bytes[i] == b'\n'
                && let Ok(next) = u32::try_from(i + 1)
            {
                starts.push(next);
            }
            i += 1;
        }
        let marks = marks(bytes, &starts);
        LineIndex { starts, marks, len }
    }

    /// Returns the number of lines. An empty text has one line.
    pub fn line_count(&self) -> usize {
        self.starts.len()
    }

    /// Updates the index in place after `text` had byte range `start..old_end`
    /// replaced with `new_len` bytes. When `lone_cr` is true, a `\r` not
    /// followed by `\n` also starts a new line.
    #[inline(never)]
    pub fn apply_edit(
        &mut self,
        text: &str,
        start: usize,
        old_end: usize,
        new_len: usize,
        lone_cr: bool,
    ) {
        let Ok(len) = u32::try_from(text.len()) else {
            *self = Self::new(text);
            return;
        };
        let bytes = text.as_bytes();
        let new_end = start + new_len;
        let first = self
            .starts
            .partition_point(|&at| (at as usize) < start.max(1));
        let after = self
            .starts
            .partition_point(|&at| (at as usize) <= old_end)
            .max(1);
        let first_line = first - 1;
        let line_start = self.starts[first_line] as usize;
        let old_tail_end = self
            .starts
            .get(after)
            .map_or(self.len as usize, |&at| at as usize);
        let delta = new_end as isize - old_end as isize;
        for at in &mut self.starts[after..] {
            *at = ((*at as usize) as isize + delta) as u32;
        }
        let scan_end = new_end.min(bytes.len());
        let mut fresh = Vec::new();
        for at in start.max(1)..=scan_end {
            let is_break = match bytes[at - 1] {
                b'\n' => true,
                b'\r' if lone_cr => bytes.get(at) != Some(&b'\n'),
                _ => false,
            };
            if is_break {
                fresh.push(at as u32);
            }
        }
        let before_len = self.starts.len();
        replace_slice(&mut self.starts, first..after, &fresh);
        let new_after =
            (after as isize + (self.starts.len() as isize - before_len as isize)) as usize;
        self.len = len;
        let tail_end = self
            .starts
            .get(new_after)
            .map_or(bytes.len(), |&at| at as usize);
        if self.marks.is_empty() && tail_end.saturating_sub(line_start) < MARK_BYTES {
            return;
        }
        let m_first = self
            .marks
            .partition_point(|m| (m.offset as usize) <= line_start);
        let m_after = self
            .marks
            .partition_point(|m| (m.offset as usize) <= old_tail_end);
        for mark in &mut self.marks[m_after..] {
            mark.offset = ((mark.offset as usize) as isize + delta) as u32;
        }
        let mut updated = Vec::new();
        for line_idx in first_line..new_after {
            let s = self.starts[line_idx] as usize;
            let e = self
                .starts
                .get(line_idx + 1)
                .map_or(tail_end, |&next| next as usize);
            let line = bytes.get(s..e).unwrap_or_default();
            if line.len() < MARK_BYTES {
                continue;
            }
            let (mut chars, mut utf16) = (0, 0);
            for (index, part) in line.as_chunks::<MARK_BYTES>().0.iter().enumerate() {
                chars += chars_in(part);
                utf16 += utf16_in(part);
                updated.push(ColumnMark {
                    offset: (s + (index + 1) * MARK_BYTES) as u32,
                    chars: chars as u32,
                    utf16: utf16 as u32,
                });
            }
        }
        replace_slice(&mut self.marks, m_first..m_after, &updated);
    }

    /// Returns the length of the indexed text in bytes.
    pub fn text_len(&self) -> u32 {
        self.len
    }

    /// Returns the line, from 0, that holds a byte offset.
    fn line_of(&self, offset: u32) -> usize {
        self.starts
            .partition_point(|start| *start <= offset)
            .saturating_sub(1)
    }

    /// Returns the byte range of a line (from 0) without its line break.
    pub fn line_range(&self, text: &str, line: usize) -> Option<Range<usize>> {
        let start = *self.starts.get(line)? as usize;
        let end = match self.starts.get(line + 1) {
            Some(next) => *next as usize - 1,
            None => text.len(),
        };
        let end = if end > start && text.as_bytes().get(end - 1) == Some(&b'\r') {
            end - 1
        } else {
            end
        };
        (start <= end && end <= text.len()).then_some(start..end)
    }

    fn column_base(&self, start: usize, end: usize) -> ColumnMark {
        let after = self
            .marks
            .partition_point(|mark| mark.offset as usize <= end);
        match after.checked_sub(1).and_then(|index| self.marks.get(index)) {
            Some(&mark) if mark.offset as usize > start => mark,
            _ => ColumnMark {
                offset: start as u32,
                chars: 0,
                utf16: 0,
            },
        }
    }

    /// Returns the start offset of the character at or before `offset`.
    fn floor(text: &str, offset: usize) -> usize {
        let mut offset = offset.min(text.len());
        while !text.is_char_boundary(offset) {
            offset -= 1;
        }
        offset
    }

    /// Returns the line and the column of a byte offset, both from 1. The
    /// offset after the last byte is valid. An offset inside a character
    /// counts as the start of that character. `None` means an offset after
    /// the end of the text.
    pub fn line_col(&self, text: &str, offset: u32) -> Option<LineCol> {
        if offset > self.len || offset as usize > text.len() {
            return None;
        }
        let line = self.line_of(offset);
        let start = *self.starts.get(line)? as usize;
        let end = Self::floor(text, offset as usize).max(start);
        let mark = self.column_base(start, end);
        let chars = mark.chars as usize + chars_in(text.as_bytes().get(mark.offset as usize..end)?);
        Some(LineCol {
            line: u32::try_from(line + 1).ok()?,
            col: u32::try_from(chars + 1).ok()?,
        })
    }

    /// Returns the LSP position of a byte offset. An offset after the end
    /// becomes the end of the text.
    pub fn lsp_position(&self, text: &str, offset: usize, unit: ColumnUnit) -> LspPosition {
        let offset = Self::floor(text, offset);
        let line = self.line_of(u32::try_from(offset).unwrap_or(u32::MAX));
        let start = self
            .starts
            .get(line)
            .map_or(0, |start| *start as usize)
            .min(offset);
        let character = match unit {
            ColumnUnit::Utf8 => offset - start,
            ColumnUnit::Utf16 => {
                let mark = self.column_base(start, offset);
                let rest = text.as_bytes().get(mark.offset as usize..offset);
                mark.utf16 as usize + utf16_in(rest.unwrap_or_default())
            }
        };
        LspPosition {
            line: u32::try_from(line).unwrap_or(u32::MAX),
            character: u32::try_from(character).unwrap_or(u32::MAX),
        }
    }

    /// Returns the byte offset of an LSP position. A column after the end
    /// of the line becomes the end of the line, and a line after the last
    /// line becomes the end of the text. A column inside a character
    /// becomes the start of the next character.
    pub fn lsp_offset(&self, text: &str, position: LspPosition, unit: ColumnUnit) -> usize {
        let Some(range) = self.line_range(text, position.line as usize) else {
            return text.len();
        };
        let row = text.at(range.clone());
        let wanted = position.character as usize;
        let mut units = 0;
        for (index, c) in row.char_indices() {
            if units >= wanted {
                return range.start + index;
            }
            units += match unit {
                ColumnUnit::Utf8 => c.len_utf8(),
                ColumnUnit::Utf16 => c.len_utf16(),
            };
        }
        range.end
    }
}
