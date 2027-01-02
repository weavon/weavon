use weavon_core::shared::jpeg::is_decoder_segment;

use super::{Change, Part, Reader};

const END: &[u8] = b"\xFF\xD9";
/// The marker and the length before the data of a segment.
const SEGMENT_HEAD: usize = 4;

const JFIF: u8 = 0xE0;
const ADOBE: u8 = 0xEE;
const SCAN: u8 = 0xDA;

/// The parts of a JPEG file that a decoder does not need (ISO/IEC 10918-1, Annex B).
/// The first JFIF header and the first Adobe header set how a reader shows the colors,
/// so a header with no text replaces them.
pub(super) fn parts(data: &[u8]) -> Option<Vec<Part>> {
    if !data.starts_with(b"\xFF\xD8") {
        return None;
    }
    let mut parts = Vec::new();
    let mut headers = Vec::new();
    let mut has_scan = false;
    let mut at = 2;
    loop {
        let start = at;
        // A decoder looks for the next marker, so other bytes can hide here.
        while !matches!(data.get(at..), None | Some([] | [0xFF, 0xC0..=0xCF | 0xD9..=0xFE, ..])) {
            at += 1;
        }
        if at > start {
            parts.push(removed(start, start, at));
        }
        let Some(&[_, marker]) = data.get(at..at + 2) else {
            if !has_scan {
                return None;
            }
            parts.push(Part {
                change: Change::Metadata(END.to_vec()),
                ..removed(at, at, at)
            });
            return Some(parts);
        };
        if marker == END[1] {
            parts.push(removed(at + 2, at + 2, data.len()));
            return Some(parts);
        }
        let mut reader = Reader { data, at: at + 2 };
        let len = reader.number(2)?;
        let body = reader.take(len.checked_sub(2)?)?;
        let start = at;
        at = reader.at;
        if is_decoder_segment(marker, body) {
            if marker == SCAN {
                has_scan = true;
                at = scan_end(data, at);
            }
            continue;
        }
        let mut part = removed(start, start + SEGMENT_HEAD, at);
        if let Some(clean) = header(marker, body)
            && !headers.contains(&marker)
        {
            headers.push(marker);
            if clean == body {
                continue;
            }
            let head = data.get(start..start + SEGMENT_HEAD)?;
            part.change = Change::Metadata([head, &clean].concat());
        }
        parts.push(part);
    }
}

fn removed(start: usize, text: usize, end: usize) -> Part {
    Part {
        place: start..end,
        text: text..end,
        change: Change::Metadata(Vec::new()),
    }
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

/// The transform of the Adobe header sets the color space of the image.
fn header(marker: u8, body: &[u8]) -> Option<Vec<u8>> {
    match (marker, body) {
        (JFIF, [b'J', b'F', b'I', b'F', 0, fields @ ..]) if fields.len() == 9 => {
            Some(match fields {
                [1, 0..=2, 0..=2, x1 @ ..b' ', x2, y1 @ ..b' ', y2, 0, 0]
                    if x1 | x2 != 0 && y1 | y2 != 0 =>
                {
                    body.to_vec()
                }
                _ => b"JFIF\0\x01\x01\0\0\x01\0\x01\0\0".to_vec(),
            })
        }
        (ADOBE, [b'A', b'd', b'o', b'b', b'e', fields @ ..]) if fields.len() == 7 => {
            let transform = body.last().copied().unwrap_or_default().min(2);
            Some([&b"Adobe\0\x64\0\0\0\0"[..], &[transform]].concat())
        }
        _ => None,
    }
}
