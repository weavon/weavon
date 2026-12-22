//! The manifest store in a file. A JPEG file has the store in the segments
//! APP11, and a PNG file and a RIFF file have it in a chunk. In each other
//! file, the store is one range of bytes, and [`scan`] finds it by the type of
//! its first superbox.

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use weavon_plugin_kit::{read, read_failure};
use weavon_plugin_sdk::{Failure, Input};

use super::scan;
use super::store::STORE;
use crate::digest::Budget;

pub(super) const MAX_STORE_BYTES: u64 = 4 << 20;
/// The length of the headers of the boxes `jumb` and `jumd` and of the type.
const STORE_HEAD_LEN: usize = 32;
/// The largest number of segments before the image data of a JPEG file.
const MAX_SEGMENTS: usize = 1 << 14;
/// The largest number of segments with a part of a box.
const MAX_BOX_SEGMENTS: usize = 1 << 12;
/// The largest number of chunks of a PNG file or a RIFF file.
const MAX_CHUNKS: usize = 1 << 16;

/// A manifest store in a file.
pub(super) struct Found {
    /// The box of the store.
    pub(super) bytes: Vec<u8>,
    /// The ranges of the file that hold the box and the headers around it. A
    /// digest of the file cannot cover them.
    pub(super) places: Vec<Range<u64>>,
    /// The number of manifest stores in the file. The other fields are of the
    /// last one.
    pub(super) count: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Container {
    /// Only JUMBF boxes.
    Jumbf,
    Jpeg,
    Png,
    Pdf,
    Riff,
    Tiff,
    /// The ISO base media file format, such as MP4, HEIC, and AVIF.
    Media,
}

impl Container {
    fn of(head: &[u8]) -> Option<Container> {
        let at_four = head.get(4..8).unwrap_or_default();
        Some(match head {
            _ if at_four == b"jumb" => Container::Jumbf,
            [0xFF, 0xD8, 0xFF, ..] => Container::Jpeg,
            [0x89, b'P', b'N', b'G', b'\r', b'\n', ..] => Container::Png,
            [b'%', b'P', b'D', b'F', b'-', ..] => Container::Pdf,
            [b'R', b'I', b'F', b'F', ..] => Container::Riff,
            [b'I', b'I', 42, 0, ..] | [b'M', b'M', 0, 42, ..] => Container::Tiff,
            _ if at_four == b"ftyp" => Container::Media,
            _ => return None,
        })
    }

    pub(super) fn name(self) -> &'static str {
        match self {
            Container::Jumbf => "JUMBF",
            Container::Jpeg => "JPEG",
            Container::Png => "PNG",
            Container::Pdf => "PDF",
            Container::Riff => "RIFF",
            Container::Tiff => "TIFF",
            Container::Media => "ISO base media",
        }
    }
}

pub(crate) fn is_container(head: &[u8]) -> bool {
    Container::of(head).is_some()
}

/// Finds the container of `input` and reads its last manifest store, or `None`
/// for a file with no store. The search takes its fuel from `budget`.
pub(super) fn open(
    input: &Input,
    budget: &mut Budget,
) -> Result<(Container, Option<Found>), Failure> {
    let head = read(input, 0, input.len().min(16), 16)?;
    let container = Container::of(&head).ok_or(Failure::UnknownFormat)?;
    let found = match container {
        Container::Jumbf => Some(Found::read(input, 0..input.len(), Vec::new(), 1)?),
        Container::Jpeg => jpeg(input)?,
        Container::Png => chunks(input, 8..input.len(), png_chunk)?,
        Container::Riff => {
            let len = head.get(4..8).and_then(<[u8]>::first_chunk);
            let end = 8 + u64::from(u32::from_le_bytes(*len.ok_or(Failure::Malformed)?));
            chunks(input, 12..end, riff_chunk)?
        }
        Container::Pdf => scan::pdf(input, budget)?,
        Container::Tiff | Container::Media => scan::first(input, budget)?,
    };
    Ok((container, found))
}

impl Found {
    /// Reads the box in the range `store`. `around` has the ranges of the
    /// headers around the box.
    pub(super) fn read(
        input: &Input,
        store: Range<u64>,
        around: Vec<Range<u64>>,
        count: usize,
    ) -> Result<Found, Failure> {
        let len = store.end - store.start;
        let bytes = read(input, store.start, len, MAX_STORE_BYTES)?;
        let mut places = around;
        places.push(store);
        Ok(Found {
            bytes,
            places,
            count,
        })
    }
}

/// The length of the store whose box starts with `head`, or `None` for a
/// different box. A box with the length 0 continues to the end of the data
/// around it. A store below the cap needs no long header.
fn store_len(head: &[u8]) -> Option<u32> {
    let (len, rest) = head.split_first_chunk()?;
    let (name, rest) = rest.split_first_chunk::<4>()?;
    let (_, rest) = rest.split_first_chunk::<4>()?;
    let kind = rest.strip_prefix(b"jumd")?;
    (name == b"jumb" && kind == STORE).then_some(u32::from_be_bytes(*len))
}

pub(super) fn store_len_at(input: &Input, start: u64) -> Result<Option<u32>, Failure> {
    let mut head = [0; STORE_HEAD_LEN];
    input.read_at(start, &mut head).map_err(read_failure)?;
    Ok(store_len(&head))
}

/// The range of a store in data that ends at `end`.
pub(super) fn store_range(start: u64, len: u32, end: u64) -> Range<u64> {
    match len {
        0 => start..end,
        len => start..start + u64::from(len),
    }
}

struct Chunk {
    is_store: bool,
    len: u32,
    /// The number of bytes after the data, for a checksum or for padding.
    tail: u64,
}

/// The chunk with the header `head`, or `None` for the last chunk.
fn png_chunk(head: [u8; 8]) -> Option<Chunk> {
    let [l0, l1, l2, l3, name @ ..] = head;
    (name != *b"IEND").then_some(Chunk {
        is_store: name == *b"caBX",
        len: u32::from_be_bytes([l0, l1, l2, l3]),
        tail: 4,
    })
}

fn riff_chunk(head: [u8; 8]) -> Option<Chunk> {
    let [n0, n1, n2, n3, len @ ..] = head;
    let len = u32::from_le_bytes(len);
    Some(Chunk {
        is_store: [n0, n1, n2, n3] == *b"C2PA",
        len,
        tail: u64::from(len % 2),
    })
}

/// Finds the last store in the chunks of the range `chunks` of the file.
fn chunks(
    input: &Input,
    chunks: Range<u64>,
    chunk: fn([u8; 8]) -> Option<Chunk>,
) -> Result<Option<Found>, Failure> {
    let mut last = None;
    let mut count = 0;
    let mut offset = chunks.start;
    for earlier in 0.. {
        let mut head = [0; 8];
        let len = input.read_at(offset, &mut head).map_err(read_failure)?;
        let is_last = len < head.len() || offset + 8 > chunks.end;
        let Some(chunk) = chunk(head).filter(|_| !is_last) else {
            break;
        };
        if earlier == MAX_CHUNKS {
            return Err(Failure::Limit);
        }
        let start = offset + 8;
        let end = start + u64::from(chunk.len);
        if chunk.is_store
            && let Some(len) = store_len_at(input, start)?
        {
            let store = store_range(start, len, end);
            if store.end > end {
                return Err(Failure::Malformed);
            }
            count += 1;
            last = Some((store, [offset..start, end..end + chunk.tail]));
        }
        offset = end + chunk.tail;
    }
    let found = last.map(|(store, around)| Found::read(input, store, around.to_vec(), count));
    found.transpose()
}

/// A segment APP11 with a part of a box.
struct Segment {
    /// The number of the box.
    number: u16,
    /// The number of earlier boxes with the same `number`.
    copy: usize,
    packet: u32,
    /// The offset of the marker.
    start: u64,
    data: Range<u64>,
}

/// Reads the segments APP11 up to the image data.
fn segments(input: &Input) -> Result<Vec<Segment>, Failure> {
    const APP11: u8 = 0xEB;
    const START_OF_SCAN: u8 = 0xDA;
    const END_OF_IMAGE: u8 = 0xD9;
    let mut segments = Vec::new();
    let mut boxes = HashMap::new();
    let mut offset = 2u64;
    for earlier in 0.. {
        let mut head = [0; 28];
        let len = input.read_at(offset, &mut head).map_err(read_failure)?;
        let [0xFF, marker, a, b, segment @ ..] = head else {
            break;
        };
        if len < 4 || matches!(marker, START_OF_SCAN | END_OF_IMAGE) {
            break;
        }
        if earlier == MAX_SEGMENTS {
            return Err(Failure::Limit);
        }
        if marker == 0xFF {
            // A segment can have fill bytes before its marker.
            offset += 1;
            continue;
        }
        let segment_len = u64::from(u16::from_be_bytes([a, b]));
        let end = offset + 2 + segment_len;
        if marker == APP11
            && let [
                b'J',
                b'P',
                n0,
                n1,
                z0,
                z1,
                z2,
                z3,
                l0,
                l1,
                l2,
                l3,
                b'j',
                b'u',
                b'm',
                b'b',
                ..,
            ] = segment
            && end <= input.len()
        {
            let number = u16::from_be_bytes([n0, n1]);
            let packet = u32::from_be_bytes([z0, z1, z2, z3]);
            let has_long_len = u32::from_be_bytes([l0, l1, l2, l3]) == 1;
            let header = if has_long_len { 16 } else { 8 };
            let skip = if packet == 1 { 0 } else { header };
            let data = offset + 12 + skip..end;
            if data.start > data.end {
                return Err(Failure::Malformed);
            }
            if segments.len() == MAX_BOX_SEGMENTS {
                return Err(Failure::Limit);
            }
            let (copy, packets): &mut (usize, HashSet<u32>) = boxes.entry(number).or_default();
            if !packets.insert(packet) {
                *copy += 1;
                *packets = HashSet::from([packet]);
            }
            segments.push(Segment {
                number,
                copy: *copy,
                packet,
                start: offset,
                data,
            });
        }
        offset = end;
    }
    Ok(segments)
}

/// Reads the first `len` bytes of the box in `parts`, and gives the ranges of
/// the file that hold them and the headers of their segments.
fn join(input: &Input, parts: &[Segment], len: u64) -> Result<(Vec<u8>, Vec<Range<u64>>), Failure> {
    let lens = parts.iter().map(|part| part.data.end - part.data.start);
    let mut left = len.min(lens.sum());
    if left > MAX_STORE_BYTES {
        return Err(Failure::Limit);
    }
    let mut bytes = Vec::new();
    let mut places = Vec::new();
    bytes
        .try_reserve_exact(left as usize)
        .map_err(|_| Failure::Limit)?;
    for part in parts {
        if left == 0 {
            break;
        }
        let len = left.min(part.data.end - part.data.start);
        bytes.extend(read(input, part.data.start, len, MAX_STORE_BYTES)?);
        places.push(part.start..part.data.start + len);
        left -= len;
    }
    Ok((bytes, places))
}

/// ISO/IEC 19566-5, annex D, repeats the box header in each segment, and the
/// first segment of a box has the packet number 1.
fn jpeg(input: &Input) -> Result<Option<Found>, Failure> {
    let mut segments = segments(input)?;
    segments.sort_by_key(|segment| (segment.number, segment.copy, segment.packet));
    let mut stores = Vec::new();
    for parts in segments.chunk_by(|a, b| (a.number, a.copy) == (b.number, b.copy)) {
        let (head, _) = join(input, parts, STORE_HEAD_LEN as u64)?;
        if let Some(len) = store_len(&head) {
            stores.push((parts, len));
        }
    }
    let count = stores.len();
    let start = |parts: &[Segment]| parts.first().map(|part| part.start);
    let last = stores.into_iter().max_by_key(|(parts, _)| start(parts));
    let Some((parts, len)) = last else {
        return Ok(None);
    };
    let len = if len == 0 { u64::MAX } else { len.into() };
    let (bytes, places) = join(input, parts, len)?;
    Ok(Some(Found {
        bytes,
        places,
        count,
    }))
}
