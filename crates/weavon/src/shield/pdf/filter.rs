//! The stream filters that hold text (ISO 32000-1, clause 7.4).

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

pub(super) fn decode(name: &str, data: &[u8], limit: u64) -> Result<Vec<u8>, FilterError> {
    let mut out = Output {
        bytes: Vec::new(),
        limit: usize::try_from(limit).unwrap_or(usize::MAX),
    };
    weavon_ast::match_name! { name,
        "FlateDecode" | "Fl" => return inflate(data, limit),
        "ASCIIHexDecode" | "AHx" => {
            let (bytes, _) = ascii_hex(data, out.limit);
            out.room(bytes.len())?;
            return Ok(bytes);
        },
        "ASCII85Decode" | "A85" => ascii85(data, &mut out)?,
        "RunLengthDecode" | "RL" => run_length(data, &mut out)?,
        other => return Err(FilterError::Unsupported(other.to_owned())),
    }
    Ok(out.bytes)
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
    let mut out = vec![0u8; total];
    for row in 0..rows {
        let src = &data[row * row_bytes..(row + 1) * row_bytes];
        let filter = src[0];
        let dst_start = row * stride;
        for col in 0..stride {
            let raw = src[1 + col];
            let left = if col > 0 { out[dst_start + col - 1] } else { 0 };
            let up = if row > 0 {
                out[dst_start - stride + col]
            } else {
                0
            };
            let up_left = if row > 0 && col > 0 {
                out[dst_start - stride + col - 1]
            } else {
                0
            };
            let pred = match filter {
                0 => 0,
                1 => left,
                2 => up,
                3 => ((u16::from(left) + u16::from(up)) / 2) as u8,
                4 => paeth(left, up, up_left),
                _ => return Err(FilterError::Corrupt("Predictor")),
            };
            out[dst_start + col] = raw.wrapping_add(pred);
        }
    }
    Ok(out)
}

fn paeth(a: u8, b: u8, c: u8) -> u8 {
    let (ia, ib, ic) = (i32::from(a), i32::from(b), i32::from(c));
    let p = ia + ib - ic;
    let (pa, pb, pc) = ((p - ia).abs(), (p - ib).abs(), (p - ic).abs());
    if pa <= pb && pa <= pc {
        a
    } else if pb <= pc {
        b
    } else {
        c
    }
}

/// The decoded bytes of a filter.
struct Output {
    bytes: Vec<u8>,
    limit: usize,
}

impl Output {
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

fn inflate(data: &[u8], limit: u64) -> Result<Vec<u8>, FilterError> {
    let mut out = Vec::new();
    ZlibDecoder::new(data)
        .take(limit.saturating_add(1))
        .read_to_end(&mut out)
        .map_err(|_| FilterError::Corrupt("FlateDecode"))?;
    if u64::try_from(out.len()).unwrap_or(u64::MAX) > limit {
        return Err(FilterError::TooLarge);
    }
    Ok(out)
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

fn ascii85(data: &[u8], out: &mut Output) -> Result<(), FilterError> {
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

fn run_length(data: &[u8], out: &mut Output) -> Result<(), FilterError> {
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
