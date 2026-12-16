//! The extent of stream data in the source, and the filter chain of a stream.

use weavon_core::byte_source::ByteSource;

use crate::cursor::{RangeReader, find_forward, read_range};
use crate::error::{CosError, Result};
use crate::filters::{Filter, decode, read_capped};
use crate::lexer::is_whitespace;
use crate::limits::CosLimits;
use crate::object::{Dict, Object};

const ENDSTREAM: &[u8] = b"endstream";

/// Returns the number of data bytes of a stream whose data starts at
/// `data_offset`. The `/Length` value counts when `endstream` follows it.
/// Else the data ends at the end of line before the next `endstream`.
pub(crate) fn extent(src: &dyn ByteSource, data_offset: u64, declared: Option<i64>) -> Result<u64> {
    if let Some(len) = declared.and_then(|len| u64::try_from(len).ok())
        && let Some(end) = data_offset.checked_add(len)
        && end <= src.len()
        && ends_stream(src, end)?
    {
        return Ok(len);
    }
    let Some(at) = find_forward(src, data_offset, ENDSTREAM)? else {
        return Err(CosError::malformed(
            data_offset,
            "a stream has no endstream keyword",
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

fn ends_stream(src: &dyn ByteSource, end: u64) -> Result<bool> {
    let after = read_range(src, end, 32)?;
    let start = after
        .iter()
        .position(|&byte| !is_whitespace(byte))
        .unwrap_or(after.len());
    Ok(after[start..].starts_with(ENDSTREAM))
}

/// One step of the filter chain of a stream.
pub(crate) struct Step {
    filter: Filter,
    parms: Option<Dict>,
}

/// Reads `/Filter` and `/DecodeParms` of a stream dictionary. `resolve`
/// gives the direct value of each object in them.
pub(crate) fn filter_chain(
    dict: &Dict,
    data_offset: u64,
    resolve: &mut dyn FnMut(&Object) -> Result<Object>,
) -> Result<Vec<Step>> {
    let malformed = |reason| CosError::malformed(data_offset, reason);
    let names = match dict.get(b"Filter").map(&mut *resolve).transpose()? {
        None | Some(Object::Null) => return Ok(Vec::new()),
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
    let mut parms = parms.into_iter();
    names
        .iter()
        .map(|name| {
            Ok(Step {
                filter: Filter::from_name(name)?,
                parms: parms.next().flatten(),
            })
        })
        .collect()
}

/// Reads the data of a stream and decodes it with `chain`.
pub(crate) fn decode_data(
    src: &dyn ByteSource,
    data_offset: u64,
    data_len: u64,
    chain: &[Step],
    limits: &CosLimits,
) -> Result<Vec<u8>> {
    let mut raw = RangeReader::new(src, data_offset, data_len);
    let cap = limits.max_decoded_len;
    let Some((first, rest)) = chain.split_first() else {
        return read_capped(&mut raw, cap);
    };
    let mut data = decode(
        first.filter,
        &mut raw,
        first.parms.as_ref(),
        cap,
        data_offset,
    )?;
    for step in rest {
        limits.check()?;
        data = decode(
            step.filter,
            &mut data.as_slice(),
            step.parms.as_ref(),
            cap,
            data_offset,
        )?;
    }
    Ok(data)
}
