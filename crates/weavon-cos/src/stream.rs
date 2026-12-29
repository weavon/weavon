use weavon_core::byte_source::{ByteSource, SliceSource};

use crate::cursor::{RangeReader, find_forward, read_range};
use crate::error::{CosError, Result};
use crate::filters::{Checked, Filter, FilterParms, read_capped};
use crate::limits::CosLimits;
use crate::object::{Dict, Name, Object};
use crate::syntax::{is_one_of, is_whitespace};

const ENDSTREAM: &[u8] = b"endstream";
const KEYWORD_SEARCH_LEN: usize = 64;

/// Finds a stream after a dictionary in a repair window. The second position
/// includes the full lookahead needed to decide whether to grow the window.
pub fn stream_start(bytes: &[u8], mut end: usize) -> (Option<usize>, usize) {
    while bytes.get(end).is_some_and(|&b| is_whitespace(b)) {
        end += 1;
    }
    let start = bytes.get(end..).and_then(|tail| {
        let data = tail.strip_prefix(b"stream")?;
        let data = data.strip_prefix(b"\r").unwrap_or(data);
        let data = data.strip_prefix(b"\n").unwrap_or(data);
        Some(bytes.len() - data.len())
    });
    (start, end.saturating_add(b"stream\r\n".len()))
}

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

enum Stage {
    Builtin(Filter),
    Brotli,
}

pub(crate) struct Step {
    filter: Stage,
    parms: FilterParms,
}

impl Step {
    pub(crate) fn is_brotli(&self) -> bool {
        matches!(self.filter, Stage::Brotli)
    }

    #[inline(never)]
    fn run(
        &self,
        src: &dyn ByteSource,
        offset: u64,
        len: u64,
        original: u64,
        limits: &CosLimits,
    ) -> Result<Vec<u8>> {
        let Stage::Builtin(filter) = self.filter else {
            if len.max(original) > 16 << 20 {
                return Err(CosError::Limit(crate::Limit::DecodedLen));
            }
            let coded = read_range(src, offset, len as usize)?;
            if coded.len() as u64 != len {
                return Err(CosError::malformed(0, "truncated BrotliDecode stage"));
            }
            let mut bound = limits.clone();
            bound.max_decoded_len = limits.max_decoded_len.min(len.min(original) * 128 + 65536);
            return crate::decode_brotli(&coded, &self.parms, &bound);
        };
        let mut out = Vec::new();
        filter.decode_source(src, offset, len, &self.parms, limits, &mut out)?;
        filter.undo_predictor(out, &self.parms, limits)
    }
}

pub(crate) type Codec = Vec<(Name, Option<Dict>)>;

const IMAGE_CODECS: &str = "DCTDecode DCT JPXDecode JBIG2Decode CCITTFaxDecode CCF";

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
        Some(Object::Array(items)) => {
            let mut out = Vec::with_capacity(items.len());
            for item in &items {
                match resolve(item)? {
                    Object::Name(name) => out.push(name),
                    _ => return Err(malformed("a /Filter array has an item that is not a name")),
                }
            }
            out
        }
        Some(_) => return Err(malformed("the /Filter value is not a name or an array")),
    };
    let parms = match dict.get(b"DecodeParms").map(&mut *resolve).transpose()? {
        None | Some(Object::Null) => Vec::new(),
        Some(Object::Dict(parms)) => vec![Some(parms)],
        Some(Object::Array(items)) => {
            let mut out = Vec::with_capacity(items.len());
            for item in &items {
                match resolve(item)? {
                    Object::Dict(parms) => out.push(Some(parms)),
                    Object::Null => out.push(None),
                    _ => {
                        return Err(malformed(
                            "a /DecodeParms array has an item that is not a dictionary",
                        ));
                    }
                }
            }
            out
        }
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
        .position(|(name, _)| is_one_of(name.as_bytes(), IMAGE_CODECS))
        .map_or_else(Vec::new, |at| filters.split_off(at));
    let mut steps = Vec::with_capacity(filters.len());
    for (name, parms) in filters {
        let filter = if name.as_bytes() == b"BrotliDecode" {
            Stage::Brotli
        } else {
            Stage::Builtin(
                Filter::from_name(name.as_bytes()).ok_or(CosError::UnsupportedFilter(name))?,
            )
        };
        steps.push(Step {
            filter,
            parms: FilterParms::of(parms.as_ref()),
        });
    }
    Ok((steps, codec))
}

pub(crate) fn decode_data(
    src: &dyn ByteSource,
    data_offset: u64,
    data_len: u64,
    chain: &[Step],
    limits: &CosLimits,
) -> Result<Vec<u8>> {
    decode_indexed(src, data_offset, data_len, chain, limits, &mut 0)
}

pub(crate) fn decode_indexed(
    src: &dyn ByteSource,
    data_offset: u64,
    data_len: u64,
    chain: &[Step],
    limits: &CosLimits,
    current: &mut usize,
) -> Result<Vec<u8>> {
    let Some((first, rest)) = chain.split_first() else {
        let mut raw = Checked::new(RangeReader::new(src, data_offset, data_len), limits);
        return read_capped(&mut raw, limits);
    };
    let mut data = first
        .run(src, data_offset, data_len, data_len, limits)
        .map_err(|error| error.after(data_offset))?;
    for step in rest {
        *current += 1;
        data = step
            .run(&SliceSource(&data), 0, data.len() as u64, data_len, limits)
            .map_err(|error| error.after(data_offset))?;
    }
    Ok(data)
}
