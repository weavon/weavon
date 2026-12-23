use std::ops::Range;

use super::{Part, Reader};

const COMMENT: u8 = 0x64;
const TILE_PART: u8 = 0x90;
const PACKET_START: u8 = 0x91;
const PACKET_HEADER_END: u8 = 0x92;
const TILE_DATA: u8 = 0x93;
const END: u8 = 0xD9;
/// The marker, the length and the encoding of a comment.
const COMMENT_HEAD: usize = 6;
/// The boxes of the file and of its header that a decoder needs (ISO/IEC
/// 15444-1, Annex I).
const NEEDED: [&[u8]; 9] = [
    b"jP  ", b"ftyp", b"ihdr", b"bpcc", b"colr", b"pclr", b"cmap", b"cdef", b"res ",
];

/// The parts of a JPEG 2000 file (ISO/IEC 15444-1, Annex A and Annex I). The file has
/// the lengths of its boxes and tile-parts, so spaces replace the text.
pub(super) fn parts(data: &[u8]) -> Option<Vec<Part>> {
    let mut parts = Vec::new();
    if data.starts_with(b"\xFF\x4F") {
        codestream(data, 0, &mut parts)?;
        return Some(parts);
    }
    let mut at = 0;
    while at < data.len() {
        let mut reader = Reader { data, at };
        let len = reader.number(4)?;
        let kind = reader.take(4)?;
        let end = match len {
            0 => data.len(),
            1 => at.checked_add(reader.number(8)?)?,
            len => at.checked_add(len)?,
        };
        if end < reader.at || end > data.len() {
            return None;
        }
        at = end;
        match kind {
            // The boxes of the header follow.
            b"jp2h" => at = reader.at,
            b"jp2c" => codestream(data.get(..end)?, reader.at, &mut parts)?,
            _ if NEEDED.contains(&kind) => parts.push(needed(reader.at..end)),
            _ => parts.push(removed(reader.at..end)),
        }
    }
    Some(parts)
}

fn needed(text: Range<usize>) -> Part {
    Part {
        place: text.clone(),
        text,
        replacement: None,
    }
}

fn removed(text: Range<usize>) -> Part {
    Part {
        replacement: Some(vec![b' '; text.len()]),
        ..needed(text)
    }
}

fn codestream(data: &[u8], start: usize, parts: &mut Vec<Part>) -> Option<()> {
    let mut reader = Reader {
        data,
        at: start + 2,
    };
    let mut declared_end = 0;
    while reader.at < data.len() {
        let at = reader.at;
        let &[0xFF, marker] = reader.take(2)? else {
            return None;
        };
        if marker == END {
            parts.push(removed(reader.at..data.len()));
            break;
        }
        if marker == TILE_DATA {
            if declared_end < reader.at {
                return None;
            }
            let tile_end = next_marker(data, reader.at);
            if declared_end < tile_end {
                parts.push(removed(declared_end..tile_end));
            }
            reader.at = tile_end;
            continue;
        }
        let len = reader.number(2)?;
        let body = reader.at;
        reader.take(len.checked_sub(2)?)?;
        if marker == COMMENT {
            parts.push(removed((at + COMMENT_HEAD).min(reader.at)..reader.at));
            continue;
        }
        parts.push(needed(body..reader.at));
        if marker == TILE_PART {
            let len = Reader { data, at: body + 2 }.number(4)?;
            declared_end = match len {
                0 => data.len(),
                len => at.checked_add(len)?,
            };
        }
    }
    Some(())
}

/// Apart from the two packet markers, the packets have no bytes from `FF90` to `FFFF`
/// (ISO/IEC 15444-1, A.1).
fn next_marker(data: &[u8], mut at: usize) -> usize {
    while let Some(next) = data
        .get(at..)
        .and_then(|rest| rest.iter().position(|&byte| byte == 0xFF))
    {
        at += next;
        at += match data.get(at + 1) {
            // The marker, the length and the number of the packet.
            Some(&PACKET_START) => 6,
            Some(&PACKET_HEADER_END) => 2,
            None | Some(0x00..=0x8F) => 1,
            _ => return at,
        };
    }
    data.len()
}
