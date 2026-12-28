//! The text of a document. The piece table gives the place of each range of
//! characters in the `WordDocument` stream.

use weavon_plugin_kit::work::{check_fuel, push};
use weavon_plugin_sdk::{Failure, proceed};

use crate::bytes::{Cursor, index, slice, u16_at, u32_at, units};
use crate::charset::cp1252;

use super::fib::Span;
use super::plc::Plc;

pub(super) const CELL_MARK: char = '\u{7}';
pub(super) const PARAGRAPH_MARK: char = '\r';
/// A page break or the end of a section.
const PAGE_MARK: char = '\u{C}';

/// The formatting changes that a fast save adds to a piece.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum PieceFormat<'a> {
    #[default]
    None,
    One([u8; 3]),
    Many(&'a [u8]),
}

impl PieceFormat<'_> {
    pub(super) fn bytes(&self) -> &[u8] {
        match self {
            PieceFormat::None => &[],
            PieceFormat::One(sprm) => sprm,
            PieceFormat::Many(sprms) => sprms,
        }
    }
}

/// Returns the full code of the property modifier `isprm`, for the ones that
/// the reader uses (MS-DOC section 2.9.215).
fn short_sprm(isprm: u8) -> Option<u16> {
    Some(match isprm {
        0x0C => 0x260A,
        0x18 => 0x2416,
        0x19 => 0x2417,
        0x41 => 0x0800,
        0x53 => 0x2A33,
        0x55 => 0x0835,
        0x56 => 0x0836,
        0x57 => 0x0837,
        0x5C => 0x083C,
        0x5E => 0x2A3E,
        0x68 => 0x2A48,
        0x73 => 0x2A53,
        0x75 => 0x0855,
        _ => return None,
    })
}

pub(super) struct Pieces<'a> {
    stream: &'a [u8],
    plc: Plc<'a>,
    formats: Vec<&'a [u8]>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Encoding {
    Compressed,
    Utf16,
}

impl Encoding {
    fn width(self) -> usize {
        match self {
            Encoding::Compressed => 1,
            Encoding::Utf16 => 2,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub(super) struct Segment<'a> {
    pub(super) start: u32,
    pub(super) offset: u32,
    pub(super) format: PieceFormat<'a>,
    text: &'a [u8],
    encoding: Encoding,
}

impl<'a> Segment<'a> {
    pub(super) fn len(&self) -> usize {
        self.text.len() / self.encoding.width()
    }

    pub(super) fn len_to(&self, offset: u32) -> usize {
        let bytes = index(offset.saturating_sub(self.offset));
        bytes.div_ceil(self.encoding.width()).max(1)
    }

    pub(super) fn last(self) -> Self {
        self.skip(self.len().saturating_sub(1))
    }

    fn skip(mut self, len: usize) -> Self {
        let bytes = self
            .text
            .len()
            .min(len.saturating_mul(self.encoding.width()));
        let units = u32::try_from(bytes / self.encoding.width()).unwrap_or(u32::MAX);
        self.start = self.start.saturating_add(units);
        self.offset = self
            .offset
            .saturating_add(u32::try_from(bytes).unwrap_or(u32::MAX));
        self.text = self.text.get(bytes..).unwrap_or_default();
        self
    }

    pub(super) fn take(mut self, len: usize) -> Self {
        let bytes = len.saturating_mul(self.encoding.width());
        self.text = self.text.get(..bytes).unwrap_or(self.text);
        self
    }

    pub(super) fn marks(self) -> impl Iterator<Item = (char, Segment<'a>)> {
        let mut rest = self;
        std::iter::from_fn(move || {
            let is_mark =
                |byte: &u8| matches!(char::from(*byte), CELL_MARK | PAGE_MARK | PARAGRAPH_MARK);
            let at = match rest.encoding {
                Encoding::Compressed => position(rest.text, is_mark)?,
                Encoding::Utf16 => {
                    let (units, _) = rest.text.as_chunks::<2>();
                    position(units, |[low, high]| *high == 0 && is_mark(low))?
                }
            };
            let mark = rest.skip(at);
            rest = mark.skip(1);
            Some((char::from(*mark.text.first()?), mark))
        })
    }

    pub(super) fn chars(self) -> impl Iterator<Item = char> + use<'a> {
        let (compressed, utf16): (&[u8], &[u8]) = match self.encoding {
            Encoding::Compressed => (self.text, &[]),
            Encoding::Utf16 => (&[], self.text),
        };
        let utf16 = char::decode_utf16(units(utf16));
        let utf16 = utf16.map(|ch| ch.unwrap_or(char::REPLACEMENT_CHARACTER));
        compressed.iter().copied().map(cp1252).chain(utf16)
    }
}

/// The place of the first item that `is_found` names, while the run has fuel.
fn position<T>(items: &[T], is_found: impl Fn(&T) -> bool) -> Option<usize> {
    const PART: usize = 4 << 10;
    let mut start = 0;
    for part in items.chunks(PART) {
        if let Some(at) = part.iter().position(&is_found) {
            return Some(start + at);
        }
        if !proceed(0) {
            return None;
        }
        start += part.len();
    }
    None
}

impl<'a> Pieces<'a> {
    /// Reads the `Clx` structure.
    pub(super) fn read(stream: &'a [u8], clx: &'a [u8]) -> Result<Self, Failure> {
        const FORMAT: u8 = 1;
        const PIECE_TABLE: u8 = 2;
        const PIECE: usize = 8;
        let mut cursor = Cursor(clx);
        let mut formats = Vec::new();
        loop {
            check_fuel(0)?;
            match cursor.u8() {
                Some(FORMAT) => {
                    let len = cursor.u16().ok_or(Failure::Malformed)?;
                    let sprms = cursor.take(len.into()).ok_or(Failure::Malformed)?;
                    push(&mut formats, sprms)?;
                }
                Some(PIECE_TABLE) => {
                    let len = cursor.u32().ok_or(Failure::Malformed)?;
                    let table = cursor.take(index(len)).ok_or(Failure::Malformed)?;
                    return Ok(Pieces {
                        stream,
                        plc: Plc::new(table, PIECE),
                        formats,
                    });
                }
                _ => return Err(Failure::Malformed),
            }
        }
    }

    fn piece(&self, number: usize) -> Option<Segment<'a>> {
        const COMPRESSED: u32 = 1 << 30;
        let Span { start, end } = self.plc.range(number)?;
        let item = self.plc.item(number)?;
        let place = u32_at(item, 2)?;
        let (offset, encoding) = match place & (COMPRESSED - 1) {
            offset if place & COMPRESSED == 0 => (offset, Encoding::Utf16),
            offset => (offset / 2, Encoding::Compressed),
        };
        let len = index(end.checked_sub(start)?).checked_mul(encoding.width())?;
        Some(Segment {
            start,
            offset,
            format: self.format(u16_at(item, 6)?),
            text: slice(self.stream, index(offset), len)?,
            encoding,
        })
    }

    fn format(&self, prm: u16) -> PieceFormat<'a> {
        let [low, value] = prm.to_le_bytes();
        if low & 1 == 0 {
            return short_sprm(low >> 1).map_or(PieceFormat::None, |sprm| {
                let [low, high] = sprm.to_le_bytes();
                PieceFormat::One([low, high, value])
            });
        }
        let sprms = self.formats.get(usize::from(prm >> 1));
        sprms.map_or(PieceFormat::None, |sprms| PieceFormat::Many(sprms))
    }

    pub(super) fn text(&self, span: Span) -> Text<'_, 'a> {
        Text {
            pieces: self,
            number: self.plc.find(span.start).unwrap_or(self.plc.len()),
            piece: None,
            span,
        }
    }
}

#[derive(Clone)]
pub(super) struct Text<'p, 'a> {
    pieces: &'p Pieces<'a>,
    number: usize,
    piece: Option<Segment<'a>>,
    span: Span,
}

impl<'a> Text<'_, 'a> {
    pub(super) fn position(&self) -> u32 {
        self.span.start
    }

    pub(super) fn rest_of_piece(&mut self) -> Result<Option<Segment<'a>>, Failure> {
        while self.span.start < self.span.end {
            let piece = match self.piece {
                Some(piece) => piece,
                None => {
                    check_fuel(0)?;
                    let piece = self.pieces.piece(self.number).ok_or(Failure::Malformed)?;
                    let before = self.span.start.checked_sub(piece.start);
                    piece.skip(index(before.ok_or(Failure::Malformed)?))
                }
            };
            if piece.len() > 0 {
                self.piece = Some(piece);
                return Ok(Some(piece.take(index(self.span.end - self.span.start))));
            }
            self.number += 1;
            self.piece = None;
        }
        Ok(None)
    }

    pub(super) fn pass(&mut self, segment: Segment<'a>) {
        self.piece = self.piece.map(|piece| piece.skip(segment.len()));
        self.span.start = segment.skip(segment.len()).start;
    }
}
