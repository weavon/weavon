//! The parts of an image file that can hold text.

mod jpeg;
mod jpx;

use std::ops::Range;

use super::plain;
use crate::object::{Dict, Object};
use crate::stream::Codec;

pub(crate) struct Reader<'d> {
    data: &'d [u8],
    at: usize,
}

impl<'d> Reader<'d> {
    fn take(&mut self, len: usize) -> Option<&'d [u8]> {
        let end = self.at.checked_add(len)?;
        let taken = self.data.get(self.at..end)?;
        self.at = end;
        Some(taken)
    }

    fn number(&mut self, len: usize) -> Option<usize> {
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

impl Format {
    pub(crate) fn text_parts(self, data: &[u8]) -> Option<Vec<Range<usize>>> {
        match self {
            Format::Jpeg => jpeg::text_parts(data),
            Format::Jpeg2000 => jpx::text_parts(data),
        }
    }

    /// Returns the image without each part that can hold text.
    pub(crate) fn without_metadata(self, data: &[u8]) -> Option<Vec<u8>> {
        match self {
            Format::Jpeg => jpeg::without_metadata(data),
            Format::Jpeg2000 => Some(without(data, &jpx::text_parts(data)?)),
        }
    }

    pub(crate) fn texts(self, data: &[u8]) -> Option<Vec<String>> {
        let parts = self.text_parts(data)?.into_iter();
        let head = match self {
            Format::Jpeg => jpeg::SEGMENT_HEAD,
            Format::Jpeg2000 => 0,
        };
        let texts = parts.flat_map(|part| {
            let part = &data[part];
            let is_segment = head != 0 && part.starts_with(b"\xFF");
            plain::read(part.get(head..).filter(|_| is_segment).unwrap_or(part)).texts
        });
        Some(texts.collect())
    }
}

/// Returns `true` when the image holds a match in a part that can hold text.
/// The check reads each byte of a format with no known parts.
pub(crate) fn holds(data: &[u8], format: Option<Format>, is_match: &dyn Fn(&[u8]) -> bool) -> bool {
    match format {
        Some(Format::Jpeg) => jpeg::text_parts(data).map_or_else(
            || is_match(data),
            |parts| parts.into_iter().any(|part| is_match(&data[part])),
        ),
        _ => is_match(data),
    }
}

/// Returns the dictionary of an image whose data has no filter before the
/// image codec.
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

pub(crate) fn without(data: &[u8], parts: &[Range<usize>]) -> Vec<u8> {
    let mut clean = Vec::with_capacity(data.len());
    let mut at = 0;
    for part in parts {
        clean.extend_from_slice(&data[at..part.start]);
        at = part.end;
    }
    clean.extend_from_slice(&data[at..]);
    clean
}
