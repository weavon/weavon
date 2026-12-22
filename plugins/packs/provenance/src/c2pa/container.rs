//! The manifest store in a file. A JPEG file has the store in the segments
//! APP11. In each other file, the store is one range of bytes, and the module
//! finds it by the type of its first superbox.

use weavon_plugin_kit::{read, read_failure};
use weavon_plugin_sdk::{Failure, Input, MAX_READ};

use super::jumbf::kind;

pub(super) const MAX_STORE_BYTES: u64 = 4 << 20;

const STORE: [u8; 16] = kind(b"c2pa");
/// The number of bytes from the start of the superbox to the type. These are
/// the headers of the boxes `jumb` and `jumd`. A store below the cap needs no
/// long header.
const TYPE_AT: u64 = 16;

const MAX_SEGMENTS: usize = 1 << 14;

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

/// Finds the container of `input` and reads its manifest store, or `None` for
/// a file with no store.
pub(super) fn open(input: &Input) -> Result<(Container, Option<Vec<u8>>), Failure> {
    let head = read(input, 0, input.len().min(16), 16)?;
    let container = Container::of(&head).ok_or(Failure::UnknownFormat)?;
    let store = match container {
        Container::Jumbf => Some(read(input, 0, input.len(), MAX_STORE_BYTES)?),
        Container::Jpeg => jpeg(input)?,
        _ => search(input)?,
    };
    Ok((container, store))
}

/// Reads the segments APP11 up to the image data. ISO/IEC 19566-5, annex D,
/// repeats the box header in each segment, and the first segment of a box has
/// the packet number 1.
fn jpeg(input: &Input) -> Result<Option<Vec<u8>>, Failure> {
    const APP11: u8 = 0xEB;
    const START_OF_SCAN: u8 = 0xDA;
    const END_OF_IMAGE: u8 = 0xD9;
    let mut parts: Vec<(u16, u32, u64, u64)> = Vec::new();
    let mut offset = 2u64;
    for _ in 0..MAX_SEGMENTS {
        let mut head = [0; 28];
        let len = input.read_at(offset, &mut head).map_err(read_failure)?;
        let [0xFF, marker, a, b, segment @ ..] = head else {
            break;
        };
        if len < 4 || matches!(marker, START_OF_SCAN | END_OF_IMAGE) {
            break;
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
            parts.push((number, packet, offset + 12 + skip, end));
        }
        offset = end;
    }
    parts.sort_by_key(|(number, packet, ..)| (*number, *packet));
    for parts in parts.chunk_by(|a, b| a.0 == b.0) {
        let mut store = Vec::new();
        for (_, _, start, end) in parts {
            let len = end.checked_sub(*start).ok_or(Failure::Malformed)?;
            if store.len() as u64 + len > MAX_STORE_BYTES {
                return Err(Failure::Limit);
            }
            store.extend(read(input, *start, len, MAX_STORE_BYTES)?);
        }
        if store.get(TYPE_AT as usize..32) == Some(&STORE) {
            return Ok(Some(store));
        }
    }
    Ok(None)
}

/// Finds the first superbox with the type of a manifest store and reads it.
fn search(input: &Input) -> Result<Option<Vec<u8>>, Failure> {
    let mut start = 0;
    while let Some(at) = find_type_horspool(input, start)? {
        start = at + 1;
        let Some(first) = at.checked_sub(TYPE_AT) else {
            continue;
        };
        let head = read(input, first, 16, 16)?;
        let [
            l0,
            l1,
            l2,
            l3,
            b'j',
            b'u',
            b'm',
            b'b',
            _,
            _,
            _,
            _,
            b'j',
            b'u',
            b'm',
            b'd',
        ] = head.as_slice()
        else {
            continue;
        };
        let len = u32::from_be_bytes([*l0, *l1, *l2, *l3]);
        return read(input, first, len.into(), MAX_STORE_BYTES).map(Some);
    }
    Ok(None)
}

/// Finds the type of a manifest store from the offset `start`.
fn find_type_horspool(input: &Input, mut start: u64) -> Result<Option<u64>, Failure> {
    let last = STORE.len() - 1;
    let mut steps = [STORE.len() as u8; 256];
    for (index, byte) in STORE.iter().enumerate().take(last) {
        steps[usize::from(*byte)] = (last - index) as u8;
    }
    let mut buffer = vec![0; MAX_READ];
    loop {
        let len = input.read_at(start, &mut buffer).map_err(read_failure)?;
        let bytes = buffer.get(..len).unwrap_or_default();
        let mut at = 0;
        while let Some(&end) = bytes.get(at + last) {
            if end == STORE[last] && bytes.get(at..at + STORE.len()) == Some(&STORE) {
                return Ok(Some(start + at as u64));
            }
            at += usize::from(steps[usize::from(end)]);
        }
        if len <= last {
            return Ok(None);
        }
        start += at as u64;
    }
}
