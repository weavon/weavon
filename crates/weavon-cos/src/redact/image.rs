//! The parts of an image file that can hold text.

mod jpeg;
mod jpx;

use std::ops::Range;

use super::plain;
use crate::object::{Dict, Object};
use crate::stream::Codec;

pub(crate) struct Reader<'d> {
    pub(super) data: &'d [u8],
    pub(super) at: usize,
}

impl<'d> Reader<'d> {
    pub(super) fn take(&mut self, len: usize) -> Option<&'d [u8]> {
        let end = self.at.checked_add(len)?;
        let taken = self.data.get(self.at..end)?;
        self.at = end;
        Some(taken)
    }

    pub(super) fn number(&mut self, len: usize) -> Option<usize> {
        let bytes = self.take(len)?.iter();
        let number = bytes.fold(0u64, |sum, &byte| sum << 8 | u64::from(byte));
        usize::try_from(number).ok()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Format {
    Jpeg,
    Jpeg2000,
}

pub(crate) fn format(codec: &Codec) -> Option<Format> {
    match codec.first()?.0.as_bytes() {
        b"DCTDecode" | b"DCT" => Some(Format::Jpeg),
        b"JPXDecode" => Some(Format::Jpeg2000),
        _ => None,
    }
}

struct Part {
    place: Range<usize>,
    text: Range<usize>,
    change: Change,
}

enum Change {
    /// The image needs the part, and no other part can replace it.
    None,
    Metadata(Vec<u8>),
    /// The image needs a color, so only a match replaces it. The box around the color has its
    /// length at `box_len`.
    Color {
        new: Vec<u8>,
        box_len: Range<usize>,
    },
}

impl Format {
    fn parts(self, data: &[u8]) -> Option<Vec<Part>> {
        match self {
            Format::Jpeg => jpeg::parts(data),
            Format::Jpeg2000 => jpx::parts(data),
        }
    }

    /// Returns the image without each part that `holds` finds. `strips_metadata` also removes
    /// each other part that the image does not need.
    pub(crate) fn without(
        self,
        data: &[u8],
        strips_metadata: bool,
        holds: &dyn Fn(&[u8]) -> bool,
    ) -> Option<Vec<u8>> {
        let mut out = Vec::with_capacity(data.len());
        let mut at = 0;
        let mut shorter = None;
        for part in self.parts(data)? {
            let is_metadata = matches!(part.change, Change::Metadata(_));
            if !(is_metadata && strips_metadata || holds(data.get(part.text)?)) {
                continue;
            }
            let new = match part.change {
                Change::None => continue,
                Change::Metadata(new) => new,
                Change::Color { new, box_len } => {
                    let (_, cut) = shorter.get_or_insert((box_len, 0));
                    *cut += part.place.len().checked_sub(new.len())?;
                    new
                }
            };
            out.extend_from_slice(data.get(at..part.place.start)?);
            out.extend(new);
            at = part.place.end;
        }
        out.extend_from_slice(data.get(at..)?);
        if let Some((place, cut)) = shorter {
            jpx::shorten(out.get_mut(place)?, cut)?;
        }
        Some(out)
    }

    pub(crate) fn texts(self, data: &[u8]) -> Option<Vec<String>> {
        let parts = self.parts(data)?.into_iter();
        let texts = parts.filter_map(|part| Some(plain::read(data.get(part.text)?).texts));
        Some(texts.flatten().collect())
    }
}

/// Returns `true` when the image holds a match. Only the samples of a JPEG image
/// are not read, because each other format can hold text that no part names.
pub(crate) fn holds(data: &[u8], format: Option<Format>, is_match: &dyn Fn(&[u8]) -> bool) -> bool {
    let parts = match format {
        Some(Format::Jpeg) => jpeg::parts(data),
        _ => None,
    };
    parts.map_or_else(
        || is_match(data),
        |parts| {
            let mut texts = parts.into_iter().filter_map(|part| data.get(part.text));
            texts.any(is_match)
        },
    )
}

pub(crate) fn with_codec(dict: &Dict, codec: &Codec) -> Dict {
    let mut dict = dict.clone();
    for key in "Filter DecodeParms Length DL".split(' ') {
        dict.remove(key.as_bytes());
    }
    let (filters, parms): (Vec<Object>, Vec<Object>) = codec
        .iter()
        .map(|(name, parms)| {
            (
                Object::Name(name.clone()),
                parms.clone().map_or(Object::Null, Object::Dict),
            )
        })
        .unzip();
    dict.insert("Filter", Object::Array(filters));
    if parms.iter().any(|parms| *parms != Object::Null) {
        dict.insert("DecodeParms", Object::Array(parms));
    }
    dict
}
