use flate2::{Decompress, FlushDecompress, Status};

use crate::error::{CosError, CosErrorKind};
use crate::lexer::is_white;
use crate::object::{CosValue, Dict};
use crate::predictor;

pub(crate) const MAX_FILTERS: usize = 8;

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Filter {
    pub(crate) name: Vec<u8>,
    pub(crate) parms: Option<Dict>,
}

pub(crate) fn direct_filters(dict: &Dict) -> Result<Vec<Filter>, CosError> {
    filters(dict.get(&b"Filter"[..]), dict.get(&b"DecodeParms"[..]))
}

pub(crate) fn filters(
    filter: Option<&CosValue>,
    parms: Option<&CosValue>,
) -> Result<Vec<Filter>, CosError> {
    let names: Vec<&[u8]> = match filter {
        None | Some(CosValue::Null) => Vec::new(),
        Some(CosValue::Name(name)) => vec![name],
        Some(CosValue::Array(items)) => items
            .iter()
            .map(|item| {
                item.as_name()
                    .ok_or_else(|| CosError::malformed("a /Filter item is not a name"))
            })
            .collect::<Result<_, _>>()?,
        Some(_) => return Err(CosError::malformed("/Filter is not a name or an array")),
    };
    if names.len() > MAX_FILTERS {
        return Err(CosError::limit(format!(
            "a stream has more than {MAX_FILTERS} filters"
        )));
    }
    let parms_of = |index: usize| -> Result<Option<Dict>, CosError> {
        let item = match parms {
            Some(CosValue::Array(items)) => items.get(index),
            other if index == 0 => other,
            _ => None,
        };
        match item {
            None | Some(CosValue::Null) => Ok(None),
            Some(CosValue::Dict(dict)) => Ok(Some(dict.clone())),
            Some(_) => Err(CosError::malformed("/DecodeParms is not a dictionary")),
        }
    };
    names
        .into_iter()
        .enumerate()
        .map(|(index, name)| {
            Ok(Filter {
                name: name.to_vec(),
                parms: parms_of(index)?,
            })
        })
        .collect()
}

pub(crate) fn decode(data: Vec<u8>, filters: &[Filter], limit: u64) -> Result<Vec<u8>, CosError> {
    let limit = usize::try_from(limit).unwrap_or(usize::MAX);
    if data.len() > limit {
        return Err(stream_limit(limit));
    }
    filters.iter().try_fold(data, |data, filter| {
        let parms = filter.parms.as_ref();
        match filter.name.as_slice() {
            b"FlateDecode" | b"Fl" => predictor::reverse(inflate(&data, limit)?, parms),
            b"LZWDecode" | b"LZW" => {
                let early = parms
                    .and_then(|parms| parms.get(&b"EarlyChange"[..]))
                    .and_then(CosValue::as_i64)
                    .is_none_or(|value| value != 0);
                predictor::reverse(lzw(&data, early, limit)?, parms)
            }
            b"ASCIIHexDecode" | b"AHx" => ascii_hex(&data, limit),
            b"ASCII85Decode" | b"A85" => ascii85(&data, limit),
            b"RunLengthDecode" | b"RL" => run_length(&data, limit),
            other => Err(CosError::new(
                CosErrorKind::UnsupportedFilter,
                format!(
                    "the stream filter /{} is not supported",
                    String::from_utf8_lossy(other)
                ),
            )),
        }
    })
}

fn stream_limit(limit: usize) -> CosError {
    CosError::limit(format!(
        "a stream is larger than max_stream_bytes, {limit} bytes"
    ))
}

struct BoundedOutput {
    bytes: Vec<u8>,
    limit: usize,
}

impl BoundedOutput {
    fn new(limit: usize) -> Self {
        BoundedOutput {
            bytes: Vec::new(),
            limit,
        }
    }

    fn reserve(&mut self, more: usize) -> Result<(), CosError> {
        let need = self
            .bytes
            .len()
            .checked_add(more)
            .filter(|&need| need <= self.limit)
            .ok_or_else(|| stream_limit(self.limit))?;
        if need > self.bytes.capacity() {
            let capacity = need.max(self.bytes.capacity() * 2).min(self.limit);
            self.bytes
                .try_reserve_exact(capacity - self.bytes.len())
                .map_err(|_| CosError::limit("the memory for a decoded stream is not available"))?;
        }
        Ok(())
    }

    fn extend(&mut self, bytes: &[u8]) -> Result<(), CosError> {
        self.reserve(bytes.len())?;
        self.bytes.extend_from_slice(bytes);
        Ok(())
    }

    fn repeat(&mut self, byte: u8, count: usize) -> Result<(), CosError> {
        self.reserve(count)?;
        self.bytes.resize(self.bytes.len() + count, byte);
        Ok(())
    }
}

fn inflate(data: &[u8], limit: usize) -> Result<Vec<u8>, CosError> {
    match inflate_as(data, true, limit) {
        Err(error) if error.kind() == CosErrorKind::Malformed => inflate_as(data, false, limit)
            .map_err(|raw| match raw.kind() {
                CosErrorKind::Malformed => error,
                _ => raw,
            }),
        result => result,
    }
}

fn inflate_as(data: &[u8], zlib_header: bool, limit: usize) -> Result<Vec<u8>, CosError> {
    let mut inflater = Decompress::new(zlib_header);
    let mut out = BoundedOutput::new(limit);
    let mut buffer = vec![0u8; 32 << 10];
    loop {
        let (read, written) = (inflater.total_in(), inflater.total_out());
        let input = usize::try_from(read)
            .ok()
            .and_then(|read| data.get(read..))
            .unwrap_or_default();
        let status = inflater.decompress(input, &mut buffer, FlushDecompress::None);
        let produced = usize::try_from(inflater.total_out() - written).unwrap_or(usize::MAX);
        out.extend(buffer.get(..produced).unwrap_or_default())?;
        let progressed = produced > 0 || inflater.total_in() > read;
        match status {
            Ok(Status::StreamEnd) => return Ok(out.bytes),
            Ok(_) if progressed => {}
            // A damaged or cut stream keeps the bytes before the damage, as
            // other PDF readers do.
            _ if !out.bytes.is_empty() => return Ok(out.bytes),
            _ => return Err(CosError::malformed("the FlateDecode data is not valid")),
        }
    }
}

#[derive(Clone, Copy)]
struct LzwEntry {
    prefix: u16,
    last: u8,
    first: u8,
    len: u16,
}

const LZW_CLEAR: usize = 256;
const LZW_END: usize = 257;
const LZW_MAX: usize = 4096;

fn lzw(data: &[u8], early: bool, limit: usize) -> Result<Vec<u8>, CosError> {
    let roots = (0..=255u8).map(|byte| LzwEntry {
        prefix: 0,
        last: byte,
        first: byte,
        len: 1,
    });
    let mut table: Vec<LzwEntry> = roots.collect();
    table.extend([table[0]; 2]);
    let mut out = BoundedOutput::new(limit);
    let (mut bits, mut buffer, mut width) = (0u32, 0u32, 9u32);
    let mut previous: Option<usize> = None;
    let mut bytes = data.iter();
    loop {
        while bits < width {
            let Some(&byte) = bytes.next() else {
                return Ok(out.bytes);
            };
            buffer = buffer << 8 | u32::from(byte);
            bits += 8;
        }
        bits -= width;
        let code = (buffer >> bits & ((1 << width) - 1)) as usize;
        if code == LZW_CLEAR {
            table.truncate(LZW_END + 1);
            width = 9;
            previous = None;
            continue;
        }
        if code == LZW_END {
            return Ok(out.bytes);
        }
        if let Some(prefix) = previous {
            let first = match table.get(code) {
                Some(entry) => entry.first,
                None if code == table.len() => table[prefix].first,
                _ => return Err(CosError::malformed("an LZW code is not in the table")),
            };
            if table.len() < LZW_MAX {
                let base = table[prefix];
                table.push(LzwEntry {
                    prefix: prefix as u16,
                    last: first,
                    first: base.first,
                    len: base.len + 1,
                });
            }
        } else if code > LZW_END || code >= table.len() {
            return Err(CosError::malformed("an LZW code is not in the table"));
        }
        emit_lzw(&table, code, &mut out)?;
        previous = Some(code);
        if table.len() + usize::from(early) >= 1 << width && width < 12 {
            width += 1;
        }
    }
}

fn emit_lzw(table: &[LzwEntry], code: usize, out: &mut BoundedOutput) -> Result<(), CosError> {
    let len = usize::from(table[code].len);
    out.repeat(0, len)?;
    let end = out.bytes.len();
    let mut code = code;
    for slot in out.bytes[end - len..].iter_mut().rev() {
        let entry = table[code];
        *slot = entry.last;
        code = usize::from(entry.prefix);
    }
    Ok(())
}

fn hex_digit(byte: u8) -> Option<u8> {
    char::from(byte).to_digit(16).map(|digit| digit as u8)
}

fn ascii_hex(data: &[u8], limit: usize) -> Result<Vec<u8>, CosError> {
    let mut out = BoundedOutput::new(limit);
    let mut high: Option<u8> = None;
    for &byte in data {
        if byte == b'>' {
            break;
        }
        if is_white(byte) {
            continue;
        }
        let digit = hex_digit(byte).ok_or_else(|| {
            CosError::malformed("ASCIIHexDecode data holds a byte that is not a hexadecimal digit")
        })?;
        match high.take() {
            Some(first) => out.extend(&[first << 4 | digit])?,
            None => high = Some(digit),
        }
    }
    if let Some(first) = high {
        out.extend(&[first << 4])?;
    }
    Ok(out.bytes)
}

fn ascii85(data: &[u8], limit: usize) -> Result<Vec<u8>, CosError> {
    let mut out = BoundedOutput::new(limit);
    let start = data
        .iter()
        .position(|&byte| !is_white(byte))
        .unwrap_or(data.len());
    let data = data[start..].strip_prefix(b"<~").unwrap_or(&data[start..]);
    let mut group = [0u8; 5];
    let mut filled = 0;
    for &byte in data {
        match byte {
            b'~' => break,
            b'z' if filled == 0 => out.extend(&[0; 4])?,
            b'!'..=b'u' => {
                group[filled] = byte - b'!';
                filled += 1;
                if filled == 5 {
                    out.extend(&base85_word(&group)?)?;
                    filled = 0;
                }
            }
            byte if is_white(byte) => {}
            _ => {
                return Err(CosError::malformed(
                    "ASCII85Decode data holds a byte outside the alphabet",
                ));
            }
        }
    }
    match filled {
        0 => {}
        1 => {
            return Err(CosError::malformed(
                "the last ASCII85Decode group has one character",
            ));
        }
        _ => {
            group[filled..].fill(b'u' - b'!');
            out.extend(&base85_word(&group)?[..filled - 1])?;
        }
    }
    Ok(out.bytes)
}

fn base85_word(group: &[u8; 5]) -> Result<[u8; 4], CosError> {
    let value = group
        .iter()
        .fold(0u64, |value, &digit| value * 85 + u64::from(digit));
    u32::try_from(value)
        .map(u32::to_be_bytes)
        .map_err(|_| CosError::malformed("an ASCII85Decode group is larger than 32 bits"))
}

fn run_length(data: &[u8], limit: usize) -> Result<Vec<u8>, CosError> {
    let mut out = BoundedOutput::new(limit);
    let mut rest = data;
    while let Some((&length, tail)) = rest.split_first() {
        let length = usize::from(length);
        rest = match length {
            128 => break,
            0..=127 => {
                let run = tail.get(..=length).ok_or_else(truncated_run)?;
                out.extend(run)?;
                &tail[run.len()..]
            }
            _ => {
                let (&byte, tail) = tail.split_first().ok_or_else(truncated_run)?;
                out.repeat(byte, 257 - length)?;
                tail
            }
        };
    }
    Ok(out.bytes)
}

fn truncated_run() -> CosError {
    CosError::malformed("RunLengthDecode data ends in the middle of a run")
}
