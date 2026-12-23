use std::ops::Range;

use super::Reader;

/// The boxes that a decoder needs (ISO/IEC 15444-1, Annex I).
const IMAGE_BOXES: [&[u8]; 4] = [b"jP  ", b"ftyp", b"jp2h", b"jp2c"];
const COMMENT: u8 = 0x64;
const TILE_PART: u8 = 0x90;
const TILE_DATA: u8 = 0x93;
const END: u8 = 0xD9;
/// The marker, the length and the encoding of a comment.
const COMMENT_HEAD: usize = 6;

/// Returns the parts of a JPEG 2000 file that can hold text. These are the
/// content of the boxes that a decoder does not need and of the comments (ISO/IEC
/// 15444-1, Annex A and Annex I). An ICC profile stays in its box. Returns
/// `None` when the boxes or the markers do not parse.
pub(super) fn text_parts(data: &[u8]) -> Option<Vec<Range<usize>>> {
    let mut parts = Vec::new();
    if data.starts_with(b"\xFF\x4F") {
        comments(data, 0, &mut parts)?;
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
        if !IMAGE_BOXES.contains(&kind) {
            parts.push(reader.at..end);
        } else if kind == b"jp2c" {
            comments(&data[..end], reader.at, &mut parts)?;
        }
        at = end;
    }
    Some(parts)
}

/// Adds the comments of the main header and of each tile-part header.
fn comments(data: &[u8], start: usize, parts: &mut Vec<Range<usize>>) -> Option<()> {
    let at = start + 2;
    let mut reader = Reader { data, at };
    let mut next_tile = 0;
    loop {
        let at = reader.at;
        let &[0xFF, marker] = reader.take(2)? else {
            return None;
        };
        if marker == END {
            return Some(());
        }
        if marker == TILE_DATA {
            if next_tile < reader.at {
                return None;
            }
            if next_tile >= data.len() {
                return Some(());
            }
            reader.at = next_tile;
            continue;
        }
        let len = reader.number(2)?;
        let body = reader.at;
        reader.take(len.checked_sub(2)?)?;
        if marker == COMMENT {
            parts.push((at + COMMENT_HEAD).min(reader.at)..reader.at);
        } else if marker == TILE_PART {
            let len = Reader { data, at: body + 2 }.number(4)?;
            next_tile = match len {
                0 => data.len(),
                len => at.checked_add(len)?,
            };
        }
    }
}
