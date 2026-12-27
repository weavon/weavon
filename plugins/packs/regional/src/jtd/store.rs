//! The block store `SsmgV.01` of the stream `DocumentText`. All its integers
//! have the first byte as the highest one.

use weavon_plugin_kit::work::{Work, check_fuel, sort_by};
use weavon_plugin_sdk::{Failure, has_room};

use crate::bytes::{index, slice};
use crate::inline::Style;

const STORE: &[u8] = b"SsmgV.01";
const TEXT: &[u8] = b"TextV.01";
const PIECES: &[u8] = b"QLSTV.01";
const MAX_STYLES: usize = 1 << 16;
const MAX_STREAMS: usize = 1 << 12;
/// Ichitaro writes blocks of 256.
const MIN_BLOCK: usize = 16;
/// Two pieces can name one stream. The streams of all pieces together can be
/// this number of times as long as the store.
const MAX_STORE_READS: usize = 4;

/// The measured fuel of a stream, a piece, and a block with no data.
const UNITS_PER_STREAM: u64 = 700;
const UNITS_PER_PIECE: u64 = 400;
const UNITS_PER_BLOCK: u64 = 150;
/// The measured fuel to compare the numbers of two streams.
const UNITS_PER_COMPARISON: u64 = 12;
/// The number of bytes that one unit of fuel copies is 64. A lower value also
/// limits the time of a native run.
const BYTES_PER_UNIT: usize = 16;
/// The measured fuel to read one UTF-16 unit of the text.
const UNITS_PER_TEXT_UNIT: u64 = 30;
/// The measured fuel of a style event, a property, and a byte of a property.
const UNITS_PER_EVENT: u64 = 280;
const UNITS_PER_PROPERTY: u64 = 60;
const UNITS_PER_VALUE_BYTE: u64 = 8;

#[derive(Debug, Default)]
pub(crate) struct Text {
    pub(crate) units: Vec<u16>,
    pub(crate) styles: Vec<(usize, Style)>,
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    slice(bytes, at, 4)?.try_into().ok().map(u32::from_be_bytes)
}

fn count_at(bytes: &[u8], at: usize) -> Option<usize> {
    u32_at(bytes, at).map(index)
}

struct Stream<'a> {
    number: u32,
    len: usize,
    blocks: &'a [[u8; 4]],
}

struct Store<'a> {
    blocks: &'a [u8],
    block_size: usize,
    streams: Vec<Stream<'a>>,
}

impl<'a> Store<'a> {
    fn read(bytes: &'a [u8], work: &Work) -> Result<Self, Failure> {
        let count = count_at(bytes, 8).ok_or(Failure::Malformed)?;
        if count > MAX_STREAMS {
            return Err(Failure::Limit);
        }
        work.spend(count, UNITS_PER_STREAM)?;
        Self::parse(bytes).ok_or(Failure::Malformed)
    }

    fn parse(bytes: &'a [u8]) -> Option<Self> {
        const HEADER: usize = 20;
        const ENTRY: usize = 20;
        let count = count_at(bytes, 8)?;
        let block_size = count_at(bytes, 12).filter(|&size| size >= MIN_BLOCK)?;
        let blocks_len = count_at(bytes, 16)?.checked_mul(block_size)?;
        let blocks = slice(bytes, HEADER, blocks_len)?;
        let mut rest = bytes.get(HEADER + blocks_len..)?;
        let mut streams = Vec::new();
        for _ in 0..count {
            let list_len = count_at(rest, 12)?.checked_mul(4)?;
            streams.push(Stream {
                number: u32_at(rest, 0)?,
                len: count_at(rest, 8)?,
                blocks: slice(rest, ENTRY, list_len)?.as_chunks().0,
            });
            rest = rest.get(ENTRY + list_len..)?;
        }
        sort_by(&mut streams, UNITS_PER_COMPARISON, |a, b| {
            a.number.cmp(&b.number)
        });
        streams.dedup_by_key(|stream| stream.number);
        Some(Store {
            blocks,
            block_size,
            streams,
        })
    }

    fn stream(&self, number: u32, work: &Work) -> Result<Vec<u8>, Failure> {
        let streams = &self.streams;
        let found = streams.binary_search_by_key(&number, |stream| stream.number);
        let found = found.ok().and_then(|found| streams.get(found));
        let &Stream { len, blocks, .. } = found.ok_or(Failure::Malformed)?;
        let blocks = blocks.get(..len.div_ceil(self.block_size));
        let blocks = blocks.filter(|_| len <= self.blocks.len());
        let blocks = blocks.ok_or(Failure::Malformed)?;
        let bytes = blocks.len() * self.block_size;
        work.spend(blocks.len(), UNITS_PER_BLOCK)?;
        work.spend(bytes / BYTES_PER_UNIT, 1)?;
        let mut stream = Vec::new();
        if !has_room(stream.try_reserve_exact(bytes)) {
            return Err(Failure::Limit);
        }
        for block in blocks {
            let at = index(u32::from_be_bytes(*block)).checked_mul(self.block_size);
            let block = at.and_then(|at| slice(self.blocks, at, self.block_size));
            stream.extend_from_slice(block.ok_or(Failure::Malformed)?);
        }
        stream.truncate(len);
        Ok(stream)
    }
}

pub(crate) fn read(bytes: &[u8], max_units: usize, work: &Work) -> Result<Text, Failure> {
    if !bytes.starts_with(STORE) {
        return Err(Failure::UnknownFormat);
    }
    let store = Store::read(bytes, work)?;
    let first = store.stream(0, work)?;
    let mut text = Text::default();
    let mut bytes_left = bytes.len().saturating_mul(MAX_STORE_READS);
    if first.starts_with(PIECES) {
        let count = count_at(&first, 8).ok_or(Failure::Malformed)?;
        if count > MAX_STREAMS {
            return Err(Failure::Limit);
        }
        let pieces = first.get(12..).unwrap_or_default().as_chunks::<8>().0;
        for piece in pieces.get(..count).ok_or(Failure::Malformed)? {
            let (len, number) = u32_at(piece, 0)
                .zip(u32_at(piece, 4))
                .ok_or(Failure::Malformed)?;
            work.spend(1, UNITS_PER_PIECE)?;
            let stream = store.stream(number, work)?;
            bytes_left = bytes_left.checked_sub(stream.len()).ok_or(Failure::Limit)?;
            let body = if stream.starts_with(TEXT) { 12 } else { 0 };
            text.push(
                stream.get(body..).unwrap_or_default(),
                index(len),
                max_units,
                work,
            )?;
        }
    } else if first.starts_with(TEXT) {
        let len = count_at(&first, 8).ok_or(Failure::Malformed)?;
        text.push(first.get(12..).unwrap_or_default(), len, max_units, work)?;
    } else {
        return Err(Failure::Malformed);
    }
    Ok(text)
}

impl Text {
    fn push(
        &mut self,
        bytes: &[u8],
        len: usize,
        max_units: usize,
        work: &Work,
    ) -> Result<(), Failure> {
        let size = len.checked_mul(2).ok_or(Failure::Malformed)?;
        let (units, events) = bytes.split_at_checked(size).ok_or(Failure::Malformed)?;
        if self.units.len() + len > max_units {
            return Err(Failure::Limit);
        }
        check_fuel(len as u64 * UNITS_PER_TEXT_UNIT)?;
        if !has_room(self.units.try_reserve(len)) {
            return Err(Failure::Limit);
        }
        let first = self.units.len();
        let units = units.as_chunks::<2>().0.iter();
        self.units
            .extend(units.map(|&unit| u16::from_be_bytes(unit)));
        self.push_style(first, Style::default())?;
        self.push_styles(events, first, work)
    }

    fn push_style(&mut self, at: usize, style: Style) -> Result<(), Failure> {
        if self.styles.len() == MAX_STYLES {
            return Err(Failure::Limit);
        }
        self.styles.push((at, style));
        Ok(())
    }

    fn push_styles(&mut self, mut events: &[u8], first: usize, work: &Work) -> Result<(), Failure> {
        const KEEP: u8 = 0;
        const CHANGE: u8 = 0xFE;
        const END: u8 = 0xFF;
        const UNDERLINE_KIND: u8 = 13;
        const FLAGS: u8 = 20;
        let mut at = first;
        let (mut flags, mut underline) = (0, 0);
        while let Some((&event, rest)) = events.split_first() {
            events = rest;
            work.spend(1, UNITS_PER_EVENT)?;
            match event {
                KEEP => {
                    let Some(count) = count_at(events, 0) else {
                        return Ok(());
                    };
                    at = at.saturating_add(count);
                    events = events.get(4..).unwrap_or_default();
                }
                CHANGE => {
                    while let Some(&id) = events.first()
                        && id != END
                    {
                        let len = events.get(1).copied().map(usize::from);
                        let Some(value) = len.and_then(|len| slice(events, 2, len)) else {
                            return Ok(());
                        };
                        work.spend(1, UNITS_PER_PROPERTY)?;
                        work.spend(value.len(), UNITS_PER_VALUE_BYTE)?;
                        events = events.get(2 + value.len()..).unwrap_or_default();
                        let number = value
                            .iter()
                            .fold(0_u32, |number, &byte| number << 8 | u32::from(byte));
                        match id {
                            FLAGS => flags = number,
                            UNDERLINE_KIND => underline = number,
                            _ => {}
                        }
                    }
                    events = events.get(2..).unwrap_or_default();
                    self.push_style(at, style(flags, underline))?;
                    at += 1;
                }
                _ => return Ok(()),
            }
        }
        Ok(())
    }
}

fn style(flags: u32, underline: u32) -> Style {
    const ACTIVE: u32 = 1 << 31;
    const UNDERLINED: u32 = 1 << 4;
    if flags & ACTIVE == 0 {
        return Style::default();
    }
    let is_on = |shift: u32| matches!(flags >> shift & 3, 1 | 2);
    Style {
        bold: is_on(26),
        italic: is_on(28),
        underline: flags & UNDERLINED != 0 && !matches!(underline, 0 | 0xFFFF),
        ..Style::default()
    }
}
