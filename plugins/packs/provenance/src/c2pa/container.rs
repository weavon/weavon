//! The manifest store in a file. A JPEG file has the store in the segments
//! APP11, a PNG file and a RIFF file have it in a chunk, a TIFF file has it in a
//! tag, and an ISO base media file has it in a box. A JUMBF file has only boxes.
//! In a PDF file, [`scan`] searches for the type of the store.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

use weavon_plugin_kit::work::{Work, sort_by};
use weavon_plugin_kit::{read, read_failure};
use weavon_plugin_sdk::{Failure, Input};

use super::scan;
use super::store::STORE;
use crate::digest::Budget;

pub(super) const MAX_STORE_BYTES: u64 = 4 << 20;
/// The length of the headers of the boxes `jumb` and `jumd` and of the type.
const STORE_HEAD_LEN: usize = 32;
/// The largest number of segments and fill bytes before the image data of a
/// JPEG file.
const MAX_SEGMENTS: usize = 1 << 14;
const MAX_BOX_SEGMENTS: usize = 1 << 12;
const MAX_CHUNKS: usize = 1 << 16;
const MAX_MEDIA_BOXES: usize = 1 << 16;
/// The number of other boxes that need the fuel of one box `uuid`.
const UUID_BOX_COST: usize = 4;
const MAX_TAGS: u64 = 1 << 18;
/// The number of tags that need the fuel of one directory.
const DIRECTORY_COST: u64 = 16;
// The measured fuel of each step, with one tenth more.
const UNITS_PER_SEGMENT: u64 = 400;
const UNITS_PER_BOX_SEGMENT: u64 = 2_600;
const UNITS_PER_CHUNK: u64 = 200;
const UNITS_PER_MEDIA_BOX: u64 = 200;
const UNITS_PER_TAG: u64 = 60;

pub(super) struct Found {
    pub(super) bytes: Vec<u8>,
    /// The ranges of the file that hold the box and the headers around it. The
    /// digest of the file can exclude only these ranges.
    pub(super) places: Vec<Range<u64>>,
    pub(super) count: usize,
    /// Tells whether the file has one more store, with only update manifests.
    pub(super) has_updates: bool,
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

pub(super) fn open(
    input: &Input,
    budget: &mut Budget,
) -> Result<(Container, Option<Found>), Failure> {
    let head = read(input, 0, input.len().min(16), 16)?;
    let container = Container::of(&head).ok_or(Failure::UnknownFormat)?;
    let work = budget.work();
    let found = match container {
        Container::Jumbf => Some(Found::read(input, 0..input.len(), Vec::new(), 1)?),
        Container::Jpeg => jpeg(input, work)?,
        Container::Png => chunks(input, 8..input.len(), png_chunk, work)?,
        Container::Riff => {
            let len = head.get(4..8).and_then(<[u8]>::first_chunk);
            let end = 8 + u64::from(u32::from_le_bytes(*len.ok_or(Failure::Malformed)?));
            chunks(input, 12..end, riff_chunk, work)?
        }
        Container::Pdf => scan::pdf(input, work)?,
        Container::Tiff => tiff(input, head.starts_with(b"II"), work)?,
        Container::Media => media(input, work)?,
    };
    Ok((container, found))
}

impl Found {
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
            has_updates: false,
        })
    }
}

/// The length of the store whose box starts with `head`, or `None` for a
/// different box. A box with the length 0 continues to the end of the data
/// around it. The function gives `None` for a box with a long header.
fn store_len(head: &[u8]) -> Option<u32> {
    let (len, rest) = head.split_first_chunk()?;
    let (name, rest) = rest.split_first_chunk::<4>()?;
    let (_, rest) = rest.split_first_chunk::<4>()?;
    let kind = rest.strip_prefix(b"jumd")?;
    (name == b"jumb" && kind == STORE).then_some(u32::from_be_bytes(*len))
}

fn bytes_or_zeros_at<const N: usize>(input: &Input, offset: u64) -> Result<[u8; N], Failure> {
    let mut bytes = [0; N];
    input.read_at(offset, &mut bytes).map_err(read_failure)?;
    Ok(bytes)
}

pub(super) fn store_len_at(input: &Input, start: u64) -> Result<Option<u32>, Failure> {
    let head: [u8; STORE_HEAD_LEN] = bytes_or_zeros_at(input, start)?;
    Ok(store_len(&head))
}

pub(super) fn store_range(start: u64, len: u32, end: u64) -> Range<u64> {
    match len {
        0 => start..end,
        len => start..start + u64::from(len),
    }
}

fn store_in(input: &Input, place: Range<u64>) -> Result<Option<Range<u64>>, Failure> {
    let Some(len) = store_len_at(input, place.start)? else {
        return Ok(None);
    };
    let store = store_range(place.start, len, place.end);
    if store.is_empty() || store.end > place.end {
        return Err(Failure::Malformed);
    }
    Ok(Some(store))
}

struct Chunk {
    is_store: bool,
    len: u32,
    /// The number of bytes after the data, for a checksum or for padding.
    tail: u64,
}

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

fn chunks(
    input: &Input,
    chunks: Range<u64>,
    chunk: fn([u8; 8]) -> Option<Chunk>,
    work: &Work,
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
        work.spend(1, UNITS_PER_CHUNK)?;
        let start = offset + 8;
        let end = start + u64::from(chunk.len);
        if chunk.is_store
            && let Some(store) = store_in(input, start..end)?
        {
            count += 1;
            last = Some((store, [offset..start, end..end + chunk.tail]));
        }
        offset = end + chunk.tail;
    }
    let found = last.map(|(store, around)| Found::read(input, store, around.to_vec(), count));
    found.transpose()
}

/// Reads the store in a tag of a TIFF file (C2PA 2.2, A.3.5).
fn tiff(input: &Input, is_little_endian: bool, work: &Work) -> Result<Option<Found>, Failure> {
    const STORE_TAG: u16 = 0xCD41;
    const UNDEFINED: u16 = 7;
    let short = |bytes| match is_little_endian {
        true => u16::from_le_bytes(bytes),
        false => u16::from_be_bytes(bytes),
    };
    let long = |bytes| match is_little_endian {
        true => u64::from(u32::from_le_bytes(bytes)),
        false => u64::from(u32::from_be_bytes(bytes)),
    };
    let mut last = None;
    let mut count = 0;
    let mut tags_left = MAX_TAGS;
    let mut directory = long(bytes_or_zeros_at(input, 4)?);
    let mut bytes = Vec::new();
    while directory != 0 {
        let tags = short(bytes_or_zeros_at(input, directory)?);
        let cost = DIRECTORY_COST + u64::from(tags);
        tags_left = tags_left.checked_sub(cost).ok_or(Failure::Limit)?;
        work.spend(1, cost * UNITS_PER_TAG)?;
        bytes.resize(usize::from(tags) * 12 + 4, 0);
        input
            .read_exact_at(directory + 2, &mut bytes)
            .map_err(read_failure)?;
        let (tags, next) = bytes.as_chunks();
        let mut places = tags.iter().filter_map(|tag| {
            let [t0, t1, k0, k1, l0, l1, l2, l3, s0, s1, s2, s3] = *tag;
            let start = long([s0, s1, s2, s3]);
            let is_store = short([t0, t1]) == STORE_TAG && short([k0, k1]) == UNDEFINED;
            is_store.then_some(start..start + long([l0, l1, l2, l3]))
        });
        if let Some(place) = places.next()
            && let Some(store) = store_in(input, place)?
        {
            count += 1;
            last = Some(store);
        }
        if places.next().is_some() {
            return Err(Failure::Malformed);
        }
        directory = long(*next.first_chunk().ok_or(Failure::Malformed)?);
    }
    let found = last.map(|store| Found::read(input, store, Vec::new(), count));
    found.transpose()
}

fn media_box(input: &Input, offset: u64) -> Result<([u8; 4], Range<u64>), Failure> {
    let [l0, l1, l2, l3, name @ ..]: [u8; 8] = bytes_or_zeros_at(input, offset)?;
    let start = offset + 8;
    let (start, end) = match u32::from_be_bytes([l0, l1, l2, l3]) {
        // The box continues to the end of the file.
        0 => (start, Some(input.len())),
        1 => {
            let len = u64::from_be_bytes(bytes_or_zeros_at(input, start)?);
            (start + 8, offset.checked_add(len))
        }
        len => (start, Some(offset + u64::from(len))),
    };
    let end = end.filter(|end| *end >= start).ok_or(Failure::Malformed)?;
    Ok((name, start..end))
}

/// Reads the store in a box `uuid` of an ISO base media file (C2PA 2.2, A.5).
fn media(input: &Input, work: &Work) -> Result<Option<Found>, Failure> {
    const STORE_BOX: [u8; 16] = [
        0xD8, 0xFE, 0xC3, 0xD6, 0x1B, 0x0E, 0x48, 0x3C, 0x92, 0x97, 0x58, 0x28, 0x87, 0x7E, 0xC4,
        0x81,
    ];
    let mut last = None;
    let mut count = 0;
    let mut has_updates = false;
    let mut boxes_left = MAX_MEDIA_BOXES;
    let mut offset = 0;
    while input.len() - offset >= 8 {
        let (name, data) = media_box(input, offset)?;
        let is_uuid = name == *b"uuid";
        let cost = if is_uuid { UUID_BOX_COST } else { 1 };
        boxes_left = boxes_left.checked_sub(cost).ok_or(Failure::Limit)?;
        work.spend(cost, UNITS_PER_MEDIA_BOX)?;
        offset = data.end.min(input.len());
        if !is_uuid {
            continue;
        }
        // The type, a version, the purpose up to a zero byte, and an offset
        // are before the store.
        let head: [u8; 32] = bytes_or_zeros_at(input, data.start)?;
        let Some([_, _, _, _, purpose @ ..]) = head.strip_prefix(&STORE_BOX) else {
            continue;
        };
        let purpose = purpose.split(|&byte| byte == 0).next().unwrap_or_default();
        let start = data.start + 16 + 4 + purpose.len() as u64 + 1 + 8;
        if purpose == b"update" {
            has_updates = true;
        } else if let Some(store) = store_in(input, start..data.end)? {
            count += 1;
            last = Some(store);
        }
    }
    if has_updates && last.is_none() {
        // Update manifests refer to a store in an earlier box.
        return Err(Failure::Malformed);
    }
    let found = last.map(|store| Found::read(input, store, Vec::new(), count));
    Ok(found.transpose()?.map(|found| Found {
        has_updates,
        ..found
    }))
}

struct Segment {
    number: u16,
    /// The number of earlier boxes with the same `number`.
    earlier_boxes: usize,
    packet: u32,
    start: u64,
    data: Range<u64>,
}

fn segments(input: &Input, work: &Work) -> Result<Vec<Segment>, Failure> {
    const APP11: u8 = 0xEB;
    const START_OF_SCAN: u8 = 0xDA;
    const END_OF_IMAGE: u8 = 0xD9;
    let mut segments = Vec::new();
    let mut boxes = BTreeMap::new();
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
        work.spend(1, UNITS_PER_SEGMENT)?;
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
            work.spend(1, UNITS_PER_BOX_SEGMENT)?;
            let (earlier_boxes, packets): &mut (usize, BTreeSet<u32>) =
                boxes.entry(number).or_default();
            if !packets.insert(packet) {
                *earlier_boxes += 1;
                *packets = BTreeSet::from([packet]);
            }
            segments.push(Segment {
                number,
                earlier_boxes: *earlier_boxes,
                packet,
                start: offset,
                data,
            });
        }
        offset = end;
    }
    Ok(segments)
}

/// Reads the first `len` bytes of the box in `parts`. The ranges are the places
/// in the file of these bytes and of the headers of their segments.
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
fn jpeg(input: &Input, work: &Work) -> Result<Option<Found>, Failure> {
    const UNITS_PER_COMPARISON: u64 = 50;
    let mut segments = segments(input, work)?;
    sort_by(&mut segments, UNITS_PER_COMPARISON, |a, b| {
        let key = |segment: &Segment| (segment.number, segment.earlier_boxes, segment.packet);
        key(a).cmp(&key(b))
    });
    let mut stores = Vec::new();
    for parts in
        segments.chunk_by(|a, b| (a.number, a.earlier_boxes) == (b.number, b.earlier_boxes))
    {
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
        has_updates: false,
    }))
}
