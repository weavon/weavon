use crate::gather::one;
use std::ops::Range;

use super::super::icc;
use super::{Change, Part, Reader};
use crate::pdfx::{IccHeader, Process};

const START: &[u8] = b"\xFF\x4F";
const COMMENT: u8 = 0x64;
const TILE_PART: u8 = 0x90;
const PACKET_START: u8 = 0x91;
const PACKET_HEADER_END: u8 = 0x92;
const TILE_DATA: u8 = 0x93;
const END: u8 = 0xD9;
/// The marker, the length and the encoding of a comment.
const COMMENT_HEAD: usize = 6;
const TILE_PART_LEN: usize = 10;
const CODESTREAM: &[u8] = b"jp2c";
const ENUMERATED: u8 = 1;
const RESTRICTED_PROFILE: u8 = 2;
/// ISO/IEC 15444-2, Table M.22.
const ANY_PROFILE: u8 = 3;
/// The method, the precedence and the quality of a color.
const COLOR_HEAD: usize = 3;
const SRGB: [u8; 4] = [0, 0, 0, 16];
const GRAY: [u8; 4] = [0, 0, 0, 17];
/// The boxes of the file and of its header that a decoder needs (ISO/IEC
/// 15444-1, Annex I).
const NEEDED: [&[u8]; 10] = [
    b"jP  ", b"ftyp", b"ihdr", b"bpcc", b"colr", b"pclr", b"cmap", b"cdef", b"resc", b"resd",
];

struct Jp2Header {
    len: Range<usize>,
    end: usize,
    components: Option<usize>,
}

/// The parts of a JPEG 2000 file (ISO/IEC 15444-1, Annex A and Annex I). The file has the
/// lengths of its boxes and tile-parts, so spaces replace the text.
pub(super) fn parts(data: &[u8]) -> Option<Vec<Part>> {
    let mut parts = Vec::new();
    if data.starts_with(START) {
        codestream(data, 0, &mut parts)?;
        return Some(parts);
    }
    let mut at = 0;
    let mut open_box_ends = one(data.len());
    let mut header = None;
    let mut first_codestream = None;
    while let Some(&limit) = open_box_ends.last() {
        if at == limit {
            open_box_ends.pop();
            continue;
        }
        let start = at;
        let mut reader = Reader { data, at };
        let len = reader.number(4)?;
        let kind = reader.take(4)?;
        let end = match len {
            0 => limit,
            1 => at.checked_add(reader.number(8)?)?,
            len => at.checked_add(len)?,
        };
        if end < reader.at || end > limit {
            return None;
        }
        at = end;
        let body = reader.at..end;
        let header_of_box = header
            .as_mut()
            .filter(|header: &&mut Jp2Header| open_box_ends[1..] == [header.end]);
        match (kind, header_of_box) {
            (b"jp2h" | b"res ", _) => {
                if kind == b"jp2h" && header.is_none() && open_box_ends.len() == 1 {
                    let len = match len {
                        1 => start + 8..start + 16,
                        _ => start..start + 4,
                    };
                    header = Some(Jp2Header {
                        len,
                        end,
                        components: None,
                    });
                }
                open_box_ends.push(end);
                at = body.start;
            }
            (CODESTREAM, _) => {
                first_codestream.get_or_insert(start);
                codestream(data.get(..end)?, body.start, &mut parts)?;
            }
            (b"ihdr", Some(header)) => {
                // The components come after the height and the width.
                header.components = Reader {
                    data,
                    at: body.start + 8,
                }
                .number(2);
                parts.push(needed(body));
            }
            (b"colr", Some(header)) => {
                let mut color = color(data, start..end, body.clone(), header);
                let mut kinds = data.get(body)?.windows(CODESTREAM.len());
                // This box ends with its parent box, so it can hold the image.
                if len == 0 && kinds.any(|kind| kind == CODESTREAM) {
                    color.change = Change::Needed;
                }
                parts.push(color);
            }
            _ if NEEDED.contains(&kind) => parts.push(needed(body)),
            _ => parts.push(removed(body)),
        }
    }
    // When no codestream comes after a color box, the box can hold the image.
    for part in &mut parts {
        let is_before_image = first_codestream.is_some_and(|start| part.place.end <= start);
        if matches!(part.change, Change::Color { .. }) && !is_before_image {
            part.change = Change::Needed;
        }
    }
    Some(parts)
}

#[inline(never)]
fn needed(text: Range<usize>) -> Part {
    Part {
        place: text.clone(),
        text,
        change: Change::Needed,
    }
}

fn removed(text: Range<usize>) -> Part {
    Part {
        change: Change::Metadata(vec![b' '; text.len()]),
        ..needed(text)
    }
}

/// Part of a color box (ISO/IEC 15444-1, I.5.3.3). PDF/A-2 limits a CMYK color with no profile
/// (ISO 19005-2, 6.2.4.3), so a CMYK profile stays and loses its texts.
fn color(data: &[u8], place: Range<usize>, body: Range<usize>, header: &Jp2Header) -> Part {
    let new = || {
        let &[
            RESTRICTED_PROFILE | ANY_PROFILE,
            precedence,
            quality,
            ref profile @ ..,
        ] = data.get(body.clone())?
        else {
            return None;
        };
        let space = match (IccHeader::parse(profile)?.process(), header.components) {
            (Some(Process::Gray), Some(1 | 2)) => GRAY,
            (Some(Process::Rgb), Some(3 | 4)) => SRGB,
            _ => {
                let head = data.get(place.start..body.start + COLOR_HEAD)?;
                return Some([head, &icc::without_texts(profile)?].concat());
            }
        };
        let color = [
            b"\0\0\0\x0Fcolr",
            &[ENUMERATED, precedence, quality][..],
            &space,
        ]
        .concat();
        (color.len() <= place.len()).then_some(color)
    };
    let change = new().map_or(Change::Needed, |new| Change::Color {
        new,
        header_len_place: header.len.clone(),
    });
    let profile = (body.start + COLOR_HEAD).min(body.end)..body.end;
    let is_profile = data
        .get(profile.clone())
        .is_some_and(|profile| IccHeader::parse(profile).is_some());
    Part {
        place,
        text: if is_profile { profile } else { body },
        change,
    }
}

/// The length 0 means that the box ends with the file.
pub(super) fn shorten(len: &mut [u8], cut: usize) -> Option<()> {
    let old = Reader { data: len, at: 0 }.number(len.len())?;
    if old != 0 {
        let new = u64::try_from(old.checked_sub(cut)?).ok()?.to_be_bytes();
        len.copy_from_slice(new.get(new.len().checked_sub(len.len())?..)?);
    }
    Some(())
}

fn codestream(data: &[u8], start: usize, parts: &mut Vec<Part>) -> Option<()> {
    let mut reader = Reader { data, at: start };
    if reader.take(2)? != START {
        return None;
    }
    let mut tile_part = None;
    loop {
        let at = reader.at;
        let &[0xFF, marker] = reader.take(2)? else {
            return None;
        };
        if marker == END {
            parts.push(removed(reader.at..data.len()));
            return Some(());
        }
        if marker == TILE_DATA {
            let tile_end = next_marker(data, reader.at);
            // Each tile-part has a header of its own (ISO/IEC 15444-1, A.4.2). The length 0
            // means that the tile-part is the last one.
            let end = match tile_part.take()? {
                (_, 0) => tile_end,
                (start, len) => usize::checked_add(start, len)?,
            };
            if end < reader.at {
                return None;
            }
            if end < tile_end {
                parts.push(removed(end..tile_end));
            } else if end > tile_end {
                parts.push(needed(reader.at..tile_end));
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
            if len != TILE_PART_LEN {
                return None;
            }
            tile_part = Some((at, Reader { data, at: body + 2 }.number(4)?));
        }
    }
}

/// Apart from the two packet markers, the packets have no bytes from `FF90` to `FFFF`
/// (ISO/IEC 15444-1, A.1).
fn next_marker(data: &[u8], mut at: usize) -> usize {
    while let Some(next) = data
        .get(at..)
        .and_then(|rest| rest.iter().position(|&byte| byte == 0xFF))
    {
        at += next;
        at += match data.get(at + 1..).unwrap_or_default() {
            // The marker, the length 4 and the number of the packet.
            [PACKET_START, 0, 4, ..] => 6,
            [PACKET_HEADER_END, ..] => 2,
            [] | [0x00..=0x8F, ..] => 1,
            _ => return at,
        };
    }
    data.len()
}
