use std::ops::Range;

use super::Reader;

/// The marker and the length before the data of a segment.
pub(super) const SEGMENT_HEAD: usize = 4;

const JFIF: u8 = 0xE0;
const ADOBE: u8 = 0xEE;
const SCAN: u8 = 0xDA;

enum Part {
    /// A segment that a decoder needs.
    Image,
    Scan,
    /// The JFIF header or the Adobe header. They set how a reader shows the
    /// colors.
    Header(u8),
    /// An application segment, a comment segment, a segment of an unknown
    /// kind, or bytes that belong to no segment.
    Text,
}

/// Splits a JPEG file into its segments (ISO/IEC 10918-1, Annex B). A scan
/// belongs to the segment that starts it. Returns `None` for data that is no
/// JPEG file.
fn parts(data: &[u8]) -> Option<Vec<(Part, Range<usize>)>> {
    if !data.starts_with(b"\xFF\xD8") {
        return None;
    }
    let mut parts = Vec::new();
    let mut at = 2;
    while at < data.len() {
        let start = at;
        // A decoder looks for the next marker, so other bytes can hide here.
        while !matches!(data.get(at..), None | Some([] | [0xFF, 0xC0..=0xCF | 0xD9..=0xFE, ..])) {
            at += 1;
        }
        if at > start {
            parts.push((Part::Text, start..at));
        }
        let Some(&[_, marker]) = data.get(at..at + 2) else {
            break;
        };
        if marker == 0xD9 {
            if at + 2 < data.len() {
                parts.push((Part::Text, at + 2..data.len()));
            }
            break;
        }
        let mut reader = Reader { data, at: at + 2 };
        let len = reader.number(2)?;
        let body = reader.take(len.checked_sub(2)?)?;
        let mut end = reader.at;
        let part = match marker {
            JFIF if body.len() == 14 && body.starts_with(b"JFIF\0") => Part::Header(marker),
            ADOBE if body.len() == 12 && body.starts_with(b"Adobe") => Part::Header(marker),
            SCAN => {
                end = scan_end(data, end);
                Part::Scan
            }
            0xC0..=0xDD if marker != 0xC8 => Part::Image,
            _ => Part::Text,
        };
        parts.push((part, at..end));
        at = end;
    }
    Some(parts)
}

fn scan_end(data: &[u8], mut at: usize) -> usize {
    while let Some(next) = data
        .get(at..)
        .and_then(|rest| rest.iter().position(|&byte| byte == 0xFF))
    {
        at += next;
        match data.get(at + 1) {
            Some(0x00 | 0x01 | 0xD0..=0xD7) => at += 2,
            Some(0xFF) => at += 1,
            _ => return at,
        }
    }
    data.len()
}

/// Returns the parts of a JPEG file that can hold text. These are the
/// application and comment segments, each segment of an unknown kind, and
/// the bytes that belong to no segment.
pub(super) fn text_parts(data: &[u8]) -> Option<Vec<Range<usize>>> {
    let parts = parts(data)?.into_iter();
    let texts = parts.filter(|(part, _)| matches!(part, Part::Text));
    Some(texts.map(|(_, place)| place).collect())
}

/// Returns the image with a plain JFIF header, a plain Adobe header and no
/// other application segment, comment or unknown byte. Returns `None` for a
/// file with no scan.
pub(super) fn without_metadata(data: &[u8]) -> Option<Vec<u8>> {
    let mut clean = Vec::with_capacity(data.len());
    clean.extend_from_slice(b"\xFF\xD8");
    let mut found = Vec::new();
    let mut has_scan = false;
    for (part, place) in parts(data)? {
        match part {
            Part::Image => clean.extend_from_slice(&data[place]),
            Part::Scan => {
                has_scan = true;
                clean.extend_from_slice(&data[place]);
            }
            Part::Header(marker) if !found.contains(&marker) => {
                let body = &data[place.start + SEGMENT_HEAD..place.end];
                clean.extend_from_slice(&data[place.start..place.start + SEGMENT_HEAD]);
                clean.extend(header(marker, body));
                found.push(marker);
            }
            _ => {}
        }
    }
    clean.extend_from_slice(b"\xFF\xD9");
    has_scan.then_some(clean)
}

/// The header with no thumbnail and no unknown value. The transform of the
/// Adobe header sets the color space of the image.
fn header(marker: u8, body: &[u8]) -> Vec<u8> {
    match (marker, body) {
        (JFIF, [.., 1, 0..=2, 0..=2, x1, x2, y1, y2, 0, 0]) if x1 | x2 != 0 && y1 | y2 != 0 => {
            body.to_vec()
        }
        (JFIF, _) => b"JFIF\0\x01\x01\0\0\x01\0\x01\0\0".to_vec(),
        _ => {
            let transform = body.last().copied().unwrap_or_default().min(2);
            [&b"Adobe\0\x64\0\0\0\0"[..], &[transform]].concat()
        }
    }
}
