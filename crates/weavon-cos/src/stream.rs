use std::io::Read;

use weavon_core::byte_source::ByteSource;

use crate::cursor::{RangeReader, find_forward, read_range};
use crate::error::{CosError, Result};
use crate::filters::{Checked, Filter, FilterParms, read_capped};
use crate::limits::CosLimits;
use crate::object::{Dict, Name, Object};
use crate::syntax::is_whitespace;

const ENDSTREAM: &[u8] = b"endstream";
const KEYWORD_SEARCH_LEN: usize = 64;

pub(crate) fn extent(
    src: &dyn ByteSource,
    data_offset: u64,
    declared: Option<i64>,
    limits: &CosLimits,
) -> Result<u64> {
    if let Some(len) = declared.and_then(|len| u64::try_from(len).ok())
        && let Some(end) = data_offset.checked_add(len)
        && end <= src.len()
        && followed_by(src, end, ENDSTREAM)?
    {
        return Ok(len);
    }
    let ends_object = |at: u64| followed_by(src, at + ENDSTREAM.len() as u64, b"endobj");
    let Some(at) = find_forward(src, data_offset, ENDSTREAM, limits, ends_object)? else {
        return Err(CosError::malformed(
            data_offset,
            "a stream has no endstream keyword that endobj follows",
        ));
    };
    let from = at.saturating_sub(2).max(data_offset);
    let before = read_range(src, from, (at - from) as usize)?;
    let eol = if before.ends_with(b"\r\n") {
        2
    } else if before.ends_with(b"\n") || before.ends_with(b"\r") {
        1
    } else {
        0
    };
    Ok(at - data_offset - eol)
}

fn followed_by(src: &dyn ByteSource, at: u64, keyword: &[u8]) -> Result<bool> {
    let after = read_range(src, at, KEYWORD_SEARCH_LEN)?;
    let start = after
        .iter()
        .position(|&byte| !is_whitespace(byte))
        .unwrap_or(after.len());
    Ok(after[start..].starts_with(keyword))
}

pub(crate) struct Step {
    filter: Filter,
    parms: FilterParms,
}

impl Step {
    fn run<R: Read>(&self, input: impl Fn() -> R, limits: &CosLimits) -> Result<Vec<u8>> {
        let mut out = Vec::new();
        self.filter
            .decode_from(input, &self.parms, limits, &mut out)?;
        self.filter.undo_predictor(out, &self.parms, limits)
    }
}

pub(crate) type Codec = Vec<(Name, Option<Dict>)>;

const IMAGE_CODECS: [&[u8]; 6] = [
    b"DCTDecode",
    b"DCT",
    b"JPXDecode",
    b"JBIG2Decode",
    b"CCITTFaxDecode",
    b"CCF",
];

pub(crate) fn filter_chain(
    dict: &Dict,
    data_offset: u64,
    resolve: &mut dyn FnMut(&Object) -> Result<Object>,
) -> Result<Vec<Step>> {
    without_codec(split_at_image_codec(dict, data_offset, resolve)?)
}

pub(crate) fn without_codec((steps, codec): (Vec<Step>, Codec)) -> Result<Vec<Step>> {
    match codec.into_iter().next() {
        Some((name, _)) => Err(CosError::UnsupportedFilter(name)),
        None => Ok(steps),
    }
}

pub(crate) fn split_at_image_codec(
    dict: &Dict,
    data_offset: u64,
    resolve: &mut dyn FnMut(&Object) -> Result<Object>,
) -> Result<(Vec<Step>, Codec)> {
    let malformed = |reason| CosError::malformed(data_offset, reason);
    let names = match dict.get(b"Filter").map(&mut *resolve).transpose()? {
        None | Some(Object::Null) => return Ok((Vec::new(), Vec::new())),
        Some(Object::Name(name)) => vec![name],
        Some(Object::Array(items)) => items
            .iter()
            .map(|item| match resolve(item)? {
                Object::Name(name) => Ok(name),
                _ => Err(malformed("a /Filter array has an item that is not a name")),
            })
            .collect::<Result<_>>()?,
        Some(_) => return Err(malformed("the /Filter value is not a name or an array")),
    };
    let parms = match dict.get(b"DecodeParms").map(&mut *resolve).transpose()? {
        None | Some(Object::Null) => Vec::new(),
        Some(Object::Dict(parms)) => vec![Some(parms)],
        Some(Object::Array(items)) => items
            .iter()
            .map(|item| match resolve(item)? {
                Object::Dict(parms) => Ok(Some(parms)),
                Object::Null => Ok(None),
                _ => Err(malformed(
                    "a /DecodeParms array has an item that is not a dictionary",
                )),
            })
            .collect::<Result<_>>()?,
        Some(_) => {
            return Err(malformed(
                "the /DecodeParms value is not a dictionary or an array",
            ));
        }
    };
    let parms = parms.into_iter().chain(std::iter::repeat(None));
    let mut filters: Vec<(Name, Option<Dict>)> = names.into_iter().zip(parms).collect();
    let codec = filters
        .iter()
        .position(|(name, _)| IMAGE_CODECS.contains(&name.as_bytes()))
        .map_or_else(Vec::new, |at| filters.split_off(at));
    let steps = filters
        .into_iter()
        .map(|(name, parms)| {
            Ok(Step {
                filter: Filter::from_name(name.as_bytes())
                    .ok_or(CosError::UnsupportedFilter(name))?,
                parms: FilterParms::of(parms.as_ref()),
            })
        })
        .collect::<Result<_>>()?;
    Ok((steps, codec))
}

pub(crate) fn decode_data(
    src: &dyn ByteSource,
    data_offset: u64,
    data_len: u64,
    chain: &[Step],
    limits: &CosLimits,
) -> Result<Vec<u8>> {
    let raw = || Checked::new(RangeReader::new(src, data_offset, data_len), limits);
    let Some((first, rest)) = chain.split_first() else {
        return read_capped(&mut raw(), limits);
    };
    let first = first.run(raw, limits);
    rest.iter()
        .fold(first, |data, step| {
            let data = data?;
            step.run(|| Checked::new(data.as_slice(), limits), limits)
        })
        .map_err(|error| error.after(data_offset))
}
