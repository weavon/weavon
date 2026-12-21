//! The stream filters that hold text (ISO 32000-1, clause 7.4).

use std::cell::Cell;
use std::io::Read;

use flate2::read::ZlibDecoder;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum FilterError {
    Corrupt(&'static str),
    Unsupported(String),
    TooLarge,
}

impl std::fmt::Display for FilterError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FilterError::Corrupt(filter) => write!(f, "the {filter} data is not valid"),
            FilterError::Unsupported(filter) => {
                write!(f, "the scan does not decode the {filter} filter")
            }
            FilterError::TooLarge => f.write_str("the decoded stream is larger than the limit"),
        }
    }
}

/// Replaces `out` with the decoded bytes of `data`. Data that fails also counts
/// against `left`.
pub(super) fn decode(
    name: &str,
    data: &[u8],
    limit: u64,
    left: &Cell<u64>,
    out: &mut Vec<u8>,
) -> Result<(), FilterError> {
    let limit = limit.min(left.get());
    out.clear();
    let mut out = Output {
        bytes: out,
        read: 0,
        limit: usize::try_from(limit).unwrap_or(usize::MAX),
    };
    let result = weavon_ast::match_name! { name,
        "FlateDecode" | "Fl" => inflate(data, &mut out),
        "ASCIIHexDecode" | "AHx" => {
            (*out.bytes, _) = ascii_hex(data, out.limit);
            out.room(0)
        },
        "ASCII85Decode" | "A85" => ascii85(data, &mut out),
        "RunLengthDecode" | "RL" => run_length(data, &mut out),
        other => return Err(FilterError::Unsupported(other.to_owned())),
    };
    let read = out.read.max(out.bytes.len() as u64);
    left.set(left.get().saturating_sub(read));
    result
}

/// Reverses PNG row predictors (10..=15) for 8-bit samples (ISO 32000-1, clause 7.4.4.4).
pub(super) fn unpredict_png(
    data: &[u8],
    stride: usize,
    limit: u64,
) -> Result<Vec<u8>, FilterError> {
    if stride == 0 {
        return Err(FilterError::Corrupt("Predictor"));
    }
    let row_bytes = stride
        .checked_add(1)
        .ok_or(FilterError::Corrupt("Predictor"))?;
    if !data.len().is_multiple_of(row_bytes) {
        return Err(FilterError::Corrupt("Predictor"));
    }
    let rows = data.len() / row_bytes;
    let total = rows.checked_mul(stride).ok_or(FilterError::TooLarge)?;
    if u64::try_from(total).unwrap_or(u64::MAX) > limit {
        return Err(FilterError::TooLarge);
    }
    weavon_core::shared::png::decode_rows(data, stride).ok_or(FilterError::Corrupt("Predictor"))
}

/// The decoded bytes of a filter.
struct Output<'v> {
    bytes: &'v mut Vec<u8>,
    /// The bytes that a filter decoded, also those that it did not keep.
    read: u64,
    limit: usize,
}

impl Output<'_> {
    fn room(&self, count: usize) -> Result<(), FilterError> {
        if self.bytes.len().saturating_add(count) > self.limit {
            return Err(FilterError::TooLarge);
        }
        Ok(())
    }

    fn extend(&mut self, more: &[u8]) -> Result<(), FilterError> {
        self.room(more.len())?;
        self.bytes.extend_from_slice(more);
        Ok(())
    }

    fn repeat(&mut self, byte: u8, count: usize) -> Result<(), FilterError> {
        self.room(count)?;
        self.bytes.extend(std::iter::repeat_n(byte, count));
        Ok(())
    }
}

/// The filter counts the bytes of a larger Flate output first, so the buffer
/// grows one time only.
const FIRST_PART: u64 = 1 << 20;

fn inflate(data: &[u8], out: &mut Output<'_>) -> Result<(), FilterError> {
    let corrupt = |_| FilterError::Corrupt("FlateDecode");
    let limit = (out.limit as u64).saturating_add(1);
    let mut first = ZlibDecoder::new(data).take(limit.min(FIRST_PART));
    first.read_to_end(out.bytes).map_err(corrupt)?;
    if (out.bytes.len() as u64) < FIRST_PART {
        return out.room(0);
    }
    let mut all = ZlibDecoder::new(data).take(limit);
    let mut buffer = [0; 1 << 14];
    loop {
        match all.read(&mut buffer).map_err(corrupt)? {
            0 => break,
            count => out.read += count as u64,
        }
    }
    if out.read >= limit {
        return Err(FilterError::TooLarge);
    }
    let more = usize::try_from(out.read).unwrap_or(0) - out.bytes.len();
    out.bytes.reserve(more + 32);
    let mut rest = first.into_inner();
    rest.read_to_end(out.bytes).map_err(corrupt)?;
    Ok(())
}

/// Hexadecimal strings and ASCIIHexDecode share the end marker and
/// pad a final single digit with zero (ISO 32000-1, 7.3.4.3 and 7.4.2).
pub(super) fn ascii_hex(data: &[u8], limit: usize) -> (Vec<u8>, usize) {
    let mut out = Vec::new();
    let mut high = None;
    let mut used = 0;
    for &byte in data {
        used += 1;
        if byte == b'>' {
            break;
        }
        let Some(digit) = char::from(byte).to_digit(16) else {
            continue;
        };
        let digit = digit as u8;
        match high.take() {
            Some(high) => {
                out.push(high * 16 + digit);
                if out.len() > limit {
                    break;
                }
            }
            None => high = Some(digit),
        }
    }
    if let Some(high) = high {
        out.push(high * 16);
    }
    (out, used)
}

fn ascii85(data: &[u8], out: &mut Output<'_>) -> Result<(), FilterError> {
    let mut group = [0u8; 5];
    let mut count = 0;
    let mut bytes = data.iter().copied();
    if data.starts_with(b"<~") {
        bytes.nth(1);
    }
    for byte in bytes {
        match byte {
            b'~' => break,
            b'z' if count == 0 => out.extend(&[0; 4])?,
            b'!'..=b'u' => {
                if let Some(slot) = group.get_mut(count) {
                    *slot = byte - b'!';
                }
                count += 1;
                if count == 5 {
                    out.extend(&ascii85_group(&group)?)?;
                    count = 0;
                }
            }
            byte if super::lex::is_white(byte) => {}
            _ => return Err(FilterError::Corrupt("ASCII85Decode")),
        }
    }
    if count > 1 {
        for slot in group.iter_mut().skip(count) {
            *slot = 84;
        }
        let decoded = ascii85_group(&group)?;
        out.extend(decoded.get(..count - 1).unwrap_or(&[]))?;
    }
    Ok(())
}

fn ascii85_group(group: &[u8; 5]) -> Result<[u8; 4], FilterError> {
    let value = group
        .iter()
        .try_fold(0u32, |total, &digit| {
            total.checked_mul(85)?.checked_add(u32::from(digit))
        })
        .ok_or(FilterError::Corrupt("ASCII85Decode"))?;
    Ok(value.to_be_bytes())
}

fn run_length(data: &[u8], out: &mut Output<'_>) -> Result<(), FilterError> {
    let mut index = 0;
    while let Some(&length) = data.get(index) {
        index += 1;
        match length {
            128 => break,
            0..=127 => {
                let end = index + usize::from(length) + 1;
                out.extend(data.get(index..end.min(data.len())).unwrap_or(&[]))?;
                index = end;
            }
            _ => {
                if let Some(&byte) = data.get(index) {
                    out.repeat(byte, 257 - usize::from(length))?;
                }
                index += 1;
            }
        }
    }
    Ok(())
}
