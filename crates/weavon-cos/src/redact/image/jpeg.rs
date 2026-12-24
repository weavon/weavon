use super::{Change, Part, Reader};

const END: &[u8] = b"\xFF\xD9";
/// The marker and the length before the data of a segment.
const SEGMENT_HEAD: usize = 4;

const HUFFMAN_TABLES: u8 = 0xC4;
const RESERVED: u8 = 0xC8;
const ARITHMETIC_CONDITIONS: u8 = 0xCC;
const QUANTIZATION_TABLES: u8 = 0xDB;
const LINE_COUNT: u8 = 0xDC;
const RESTART_INTERVAL: u8 = 0xDD;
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
        if is_exact_decoder_segment(marker, body) {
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

fn is_exact_decoder_segment(marker: u8, body: &[u8]) -> bool {
    match marker {
        HUFFMAN_TABLES => is_full(body, |table| {
            let counts = table.get(1..17)?.iter();
            let values = counts.map(|&count| usize::from(count)).sum::<usize>();
            (table.first()? & !0x13 == 0 && values <= 256).then_some(17 + values)
        }),
        ARITHMETIC_CONDITIONS => is_full(body, |table| (table.first()? & !0x13 == 0).then_some(2)),
        QUANTIZATION_TABLES => is_full(body, |table| match table.first()? {
            0..=3 => Some(65),
            0x10..=0x13 => Some(129),
            _ => None,
        }),
        LINE_COUNT | RESTART_INTERVAL => body.len() == 2,
        SCAN => {
            let Some((&count @ 1..=4, fields)) = body.split_first() else {
                return false;
            };
            let Some((selectors, &[start, end, bits])) = fields.split_last_chunk() else {
                return false;
            };
            let (pairs, rest) = selectors.as_chunks::<2>();
            rest.is_empty()
                && pairs.len() == usize::from(count)
                && pairs.iter().all(|[_, tables]| tables & !0x33 == 0)
                && start <= 63
                && end <= 63
                && (end == 0 || start <= end)
                && bits >> 4 <= 13
                && bits & 0xF <= 13
        }
        0xC0..=0xCF if marker != RESERVED => {
            let &[precision, _, _, x1, x2, count, ref fields @ ..] = body else {
                return false;
            };
            let is_precision = match marker {
                0xC0 => precision == 8,
                0xC3 | 0xC7 | 0xCB | 0xCF => (2..=16).contains(&precision),
                _ => matches!(precision, 8 | 12),
            };
            let (components, rest) = fields.as_chunks::<3>();
            let is_factor = |factor| (1..=4).contains(&factor);
            is_precision
                && x1 | x2 != 0
                && count != 0
                && rest.is_empty()
                && components.len() == usize::from(count)
                && components.iter().all(|&[_, factors, table]| {
                    is_factor(factors >> 4) && is_factor(factors & 0xF) && table <= 3
                })
        }
        _ => false,
    }
}

fn is_full(mut body: &[u8], table_len: impl Fn(&[u8]) -> Option<usize>) -> bool {
    while !body.is_empty() {
        let Some(rest) = table_len(body).and_then(|len| body.get(len..)) else {
            return false;
        };
        body = rest;
    }
    true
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
