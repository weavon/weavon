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
    let out = match name {
        "FlateDecode" | "Fl" => inflate(data, limit)?,
        "ASCIIHexDecode" | "AHx" => ascii_hex(data),
        "ASCII85Decode" | "A85" => ascii85(data)?,
        "RunLengthDecode" | "RL" => run_length(data),
        other => return Err(FilterError::Unsupported(other.to_owned())),
    };
    if u64::try_from(out.len()).unwrap_or(u64::MAX) > limit {
        return Err(FilterError::TooLarge);
    }
    Ok(out)
}

fn inflate(data: &[u8], limit: u64) -> Result<Vec<u8>, FilterError> {
    let mut out = Vec::new();
    ZlibDecoder::new(data)
        .take(limit.saturating_add(1))
        .read_to_end(&mut out)
        .map_err(|_| FilterError::Corrupt("FlateDecode"))?;
    Ok(out)
}

fn ascii_hex(data: &[u8]) -> Vec<u8> {
    let digits: Vec<u8> = data
        .iter()
        .take_while(|&&byte| byte != b'>')
        .filter_map(|&byte| char::from(byte).to_digit(16))
        .filter_map(|digit| u8::try_from(digit).ok())
        .collect();
    digits
        .chunks(2)
        .map(|pair| pair.first().copied().unwrap_or(0) * 16 + pair.get(1).copied().unwrap_or(0))
        .collect()
}

fn ascii85(data: &[u8]) -> Result<Vec<u8>, FilterError> {
    let mut out = Vec::new();
    let mut group = [0u8; 5];
    let mut count = 0;
    let mut bytes = data.iter().copied();
    if data.starts_with(b"<~") {
        bytes.nth(1);
    }
    for byte in bytes {
        match byte {
            b'~' => break,
            b'z' if count == 0 => out.extend_from_slice(&[0; 4]),
            b'!'..=b'u' => {
                if let Some(slot) = group.get_mut(count) {
                    *slot = byte - b'!';
                }
                count += 1;
                if count == 5 {
                    out.extend_from_slice(&ascii85_group(&group)?);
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
        out.extend_from_slice(decoded.get(..count - 1).unwrap_or(&[]));
    }
    Ok(out)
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

fn run_length(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut index = 0;
    while let Some(&length) = data.get(index) {
        index += 1;
        match length {
            128 => break,
            0..=127 => {
                let end = index + usize::from(length) + 1;
                out.extend_from_slice(data.get(index..end.min(data.len())).unwrap_or(&[]));
                index = end;
            }
            _ => {
                if let Some(&byte) = data.get(index) {
                    out.extend(std::iter::repeat_n(byte, 257 - usize::from(length)));
                }
                index += 1;
            }
        }
    }
    out
}
