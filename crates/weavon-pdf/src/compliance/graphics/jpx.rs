//! The rules of PDF/A-2 for the header of a JPEG 2000 image (ISO 19005-2, 6.2.8.3).

use crate::messages::Message;

const ENUMERATED: u8 = 1;
const CMYK: u32 = 12;
const CIE_JAB: u32 = 19;

/// Returns the type and the content of each box of `data` (ISO/IEC 15444-1, I.4).
fn boxes(mut data: &[u8]) -> impl Iterator<Item = (&[u8], &[u8])> {
    std::iter::from_fn(move || {
        let (length, rest) = data.split_first_chunk()?;
        let (kind, rest) = rest.split_at_checked(4)?;
        let (header, length) = match u32::from_be_bytes(*length) {
            0 => (8, data.len()),
            1 => {
                let long = u64::from_be_bytes(*rest.first_chunk()?);
                (16, usize::try_from(long).ok()?)
            }
            length => (8, length as usize),
        };
        let content = data.get(header..length)?;
        data = &data[length..];
        Some((kind, content))
    })
}

fn is_permitted_color(specification: &[u8]) -> bool {
    match specification {
        [ENUMERATED, _, _, a, b, c, d, ..] => {
            let space = u32::from_be_bytes([*a, *b, *c, *d]);
            space != CMYK && space != CIE_JAB
        }
        [method, ..] => matches!(method, 2 | 3),
        [] => false,
    }
}

/// The color of an image with a `/ColorSpace` comes from that entry, so the header can have
/// any color specification.
pub(super) fn defect(data: &[u8], has_color_space: bool) -> Option<Message> {
    let header = boxes(data).find(|(kind, _)| kind == b"jp2h");
    let header = header.map_or(&[][..], |(_, header)| header);
    let size = boxes(header).find(|(kind, _)| kind == b"ihdr");
    let Some((_, [_, _, _, _, _, _, _, _, 0, 1 | 3 | 4, 0..=37, ..])) = size else {
        return Some(note!("has a JPEG 2000 image with no permitted header"));
    };
    let colors = || {
        let boxes = boxes(header).filter(|(kind, _)| kind == b"colr");
        boxes.map(|(_, specification)| specification)
    };
    let is_best = |specification: &&[u8]| specification.get(2) == Some(&1);
    let (best, others) = match colors().count() {
        1 => (colors().next(), 0),
        _ => (
            colors().find(is_best),
            colors().filter(is_best).skip(1).count(),
        ),
    };
    let is_permitted = others == 0 && best.is_some_and(is_permitted_color);
    (!has_color_space && !is_permitted).then_some(note!(
        "has a JPEG 2000 image with no permitted color specification"
    ))
}
