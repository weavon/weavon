//! The JPEG segments that a decoder needs (ISO/IEC 10918-1, Annex B).

const HUFFMAN_TABLES: u8 = 0xC4;
const ARITHMETIC_CONDITIONS: u8 = 0xCC;
const SCAN: u8 = 0xDA;
const QUANTIZATION_TABLES: u8 = 0xDB;
const LINE_COUNT: u8 = 0xDC;
const RESTART_INTERVAL: u8 = 0xDD;

/// Tells whether the marker starts a frame.
pub fn is_frame(marker: u8) -> bool {
    matches!(marker, 0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF)
}

/// Tells whether the segment is for the decoder and its body has no other bytes.
pub fn is_decoder_segment(marker: u8, body: &[u8]) -> bool {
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
        _ if is_frame(marker) => {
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

fn is_full(mut body: &[u8], table_len: fn(&[u8]) -> Option<usize>) -> bool {
    while !body.is_empty() {
        let Some(rest) = table_len(body).and_then(|len| body.get(len..)) else {
            return false;
        };
        body = rest;
    }
    true
}
