use std::ops::Range;

use super::Reader;

/// The boxes that a decoder needs (ISO/IEC 15444-1, Annex I).
const IMAGE_BOXES: [&[u8]; 4] = [b"jP  ", b"ftyp", b"jp2h", b"jp2c"];
const COMMENT: u8 = 0x64;
const TILE: u8 = 0x90;

/// Returns the parts of a JPEG 2000 file that can hold text. These are the
/// boxes that a decoder does not need and the comments of the main header
/// (ISO/IEC 15444-1, Annex A and Annex I). Returns `None` when the boxes do
/// not parse.
pub(crate) fn text_parts(data: &[u8]) -> Option<Vec<Range<usize>>> {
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
            parts.push(at..end);
        } else if kind == b"jp2c" {
            comments(data, reader.at, &mut parts)?;
        }
        at = end;
    }
    Some(parts)
}

fn comments(data: &[u8], start: usize, parts: &mut Vec<Range<usize>>) -> Option<()> {
    let mut reader = Reader {
        data,
        at: start + 2,
    };
    loop {
        let at = reader.at;
        let &[0xFF, marker] = reader.take(2)? else {
            return None;
        };
        if marker == TILE {
            return Some(());
        }
        let len = reader.number(2)?;
        reader.take(len.checked_sub(2)?)?;
        if marker == COMMENT {
            parts.push(at..reader.at);
        }
    }
}
