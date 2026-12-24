#[cfg(doc)]
use super::CompactTokens;

/// A contiguous range of attributes inside [`CompactTokens::attrs`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct AttrRange {
    /// Start index in [`CompactTokens::attrs`].
    pub start: u32,
    /// Number of attributes in the range.
    pub len: u32,
}

impl AttrRange {
    /// Returns the attribute slice range as `Range<usize>`.
    #[inline]
    pub fn as_range(self) -> std::ops::Range<usize> {
        let start = self.start as usize;
        start..start.saturating_add(self.len as usize)
    }

    /// Returns `true` when the range has no attributes.
    #[inline]
    pub fn is_empty(self) -> bool {
        self.len == 0
    }

    /// Returns the number of attributes in the range.
    #[inline]
    pub fn len(self) -> usize {
        self.len as usize
    }
}

#[inline]
pub(super) fn to_byte_span(start: usize, end: usize) -> (u32, u32) {
    let clamp = |offset: usize| offset.min(u32::MAX as usize) as u32;
    (clamp(start), clamp(end))
}

/// High bit of [`TextSpan::start`]: `0` = slice of source input, `1` = slice of `CompactTokens::arena`.
pub(super) const ARENA_BIT: u32 = 1 << 31;

/// Sentinel length marking a wide span whose `(start, len)` lives in `CompactTokens::wide_spans`.
pub(super) const WIDE_SPAN_LEN: u32 = u32::MAX;

/// Maximum byte offset directly representable in a compact [`TextSpan`] (`2 GiB - 1`).
pub(super) const MAX_COMPACT_OFFSET: usize = (ARENA_BIT - 1) as usize;

/// Maximum byte length directly representable in a compact [`TextSpan`] (`4 GiB - 2`).
const MAX_COMPACT_LEN: usize = (WIDE_SPAN_LEN - 1) as usize;

/// Compact `Copy` byte span into either the source input or [`CompactTokens::arena`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TextSpan {
    pub(super) start: u32,
    pub(super) len: u32,
}

impl TextSpan {
    /// An empty span resolving to `""`.
    pub const EMPTY: Self = Self { start: 0, len: 0 };

    #[inline]
    pub(crate) fn source(start: usize, len: usize) -> Self {
        debug_assert!(start <= MAX_COMPACT_OFFSET && len <= MAX_COMPACT_LEN);
        Self {
            start: (start as u32) & !ARENA_BIT,
            len: len as u32,
        }
    }

    #[inline]
    pub(crate) fn arena(start: usize, len: usize) -> Self {
        debug_assert!(start <= MAX_COMPACT_OFFSET && len <= MAX_COMPACT_LEN);
        Self {
            start: (start as u32) | ARENA_BIT,
            len: len as u32,
        }
    }

    #[inline]
    pub(super) fn is_wide(self) -> bool {
        self.len == WIDE_SPAN_LEN
    }

    /// Returns `true` when this span borrows directly from the source input.
    #[inline]
    pub fn is_source(self) -> bool {
        (self.start & ARENA_BIT) == 0
    }

    /// Returns the byte length of the text.
    #[inline]
    pub fn len(self) -> usize {
        self.len as usize
    }

    /// Returns `true` when the span is empty.
    #[inline]
    pub fn is_empty(self) -> bool {
        self.len == 0
    }

    /// Resolves this span against `input` and `arena`.
    #[inline(always)]
    pub fn resolve<'a>(self, input: &'a str, arena: &'a str) -> &'a str {
        if self.len == 0 || self.is_wide() {
            return "";
        }
        let start = (self.start & !ARENA_BIT) as usize;
        let end = start + self.len as usize;
        if (self.start & ARENA_BIT) == 0 {
            input.get(start..end).unwrap_or("")
        } else {
            arena.get(start..end).unwrap_or("")
        }
    }
}

#[inline]
pub(super) fn encode_span(
    start: usize,
    len: usize,
    is_arena: bool,
    wide_spans: &mut Vec<(usize, usize)>,
) -> TextSpan {
    if len == 0 {
        return TextSpan::EMPTY;
    }
    if start + len > MAX_COMPACT_OFFSET {
        return encode_long_span(start, len, is_arena, wide_spans);
    }
    if is_arena {
        TextSpan::arena(start, len)
    } else {
        TextSpan::source(start, len)
    }
}

/// Encodes a span that ends after [`MAX_COMPACT_OFFSET`].
#[cold]
#[inline(never)]
fn encode_long_span(
    start: usize,
    len: usize,
    is_arena: bool,
    wide_spans: &mut Vec<(usize, usize)>,
) -> TextSpan {
    if start <= MAX_COMPACT_OFFSET && len <= MAX_COMPACT_LEN {
        if is_arena {
            TextSpan::arena(start, len)
        } else {
            TextSpan::source(start, len)
        }
    } else {
        let idx = wide_spans.len();
        debug_assert!(idx <= MAX_COMPACT_OFFSET);
        wide_spans.push((start, len));
        let tag = if is_arena { ARENA_BIT } else { 0 };
        TextSpan {
            start: (idx as u32) | tag,
            len: WIDE_SPAN_LEN,
        }
    }
}
