//! The stream filters that keep their data byte for byte.

use super::value::{Dict, Value, decode_hex, is_space};
use crate::flate::{self, FlateError};

/// The reason that a stream gives no data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum FilterError {
    /// An image codec, or a filter that PDF does not define.
    Unsupported(String),
    Damaged,
    OverLimit,
}

impl From<FlateError> for FilterError {
    fn from(error: FlateError) -> Self {
        match error {
            FlateError::Damaged => Self::Damaged,
            FlateError::OverLimit => Self::OverLimit,
        }
    }
}

/// Runs one filter by its long name or its inline-image abbreviation.
pub(super) fn run(
    name: &str,
    parameters: &Dict,
    input: &[u8],
    limit: usize,
) -> Result<Vec<u8>, FilterError> {
    let out = match name {
        "FlateDecode" | "Fl" => predict(flate::zlib(input, limit)?, parameters)?,
        "LZWDecode" | "LZW" => {
            let early = parameters.get("EarlyChange").and_then(Value::integer) != Some(0);
            predict(lzw(input, early, limit)?, parameters)?
        }
        "ASCIIHexDecode" | "AHx" => {
            let end = input.iter().position(|byte| *byte == b'>');
            let digits = input.get(..end.unwrap_or(input.len())).unwrap_or_default();
            if digits
                .iter()
                .filter(|byte| !is_space(**byte))
                .count()
                .div_ceil(2)
                > limit
            {
                return Err(FilterError::OverLimit);
            }
            decode_hex(digits).ok_or(FilterError::Damaged)?
        }
        "ASCII85Decode" | "A85" => ascii85(input, limit)?,
        "RunLengthDecode" | "RL" => run_length(input, limit)?,
        "Crypt"
            if matches!(
                parameters.get("Name").and_then(Value::name),
                None | Some("Identity")
            ) =>
        {
            if input.len() > limit {
                return Err(FilterError::OverLimit);
            }
            input.to_vec()
        }
        other => return Err(FilterError::Unsupported(other.to_owned())),
    };
    if out.len() > limit {
        return Err(FilterError::OverLimit);
    }
    Ok(out)
}

fn ascii85(input: &[u8], limit: usize) -> Result<Vec<u8>, FilterError> {
    let mut out = Vec::with_capacity((input.len() / 5 * 4).min(limit));
    let mut group = [0u8; 5];
    let mut filled = 0;
    for byte in input.iter().copied().filter(|byte| !is_space(*byte)) {
        if out.len() > limit {
            return Err(FilterError::OverLimit);
        }
        match byte {
            b'~' => break,
            b'z' if filled == 0 => out.extend([0; 4]),
            b'!'..=b'u' => {
                if let Some(slot) = group.get_mut(filled) {
                    *slot = byte - b'!';
                }
                filled += 1;
                if filled == 5 {
                    out.extend(group85(group)?);
                    filled = 0;
                }
            }
            _ => return Err(FilterError::Damaged),
        }
    }
    if filled == 1 {
        return Err(FilterError::Damaged);
    }
    if filled > 1 {
        for slot in group.iter_mut().skip(filled) {
            *slot = 84;
        }
        out.extend(group85(group)?.iter().take(filled - 1));
    }
    Ok(out)
}

fn group85(group: [u8; 5]) -> Result<[u8; 4], FilterError> {
    let value = group
        .iter()
        .fold(0u64, |value, digit| value * 85 + u64::from(*digit));
    u32::try_from(value)
        .map(u32::to_be_bytes)
        .map_err(|_| FilterError::Damaged)
}

fn run_length(input: &[u8], limit: usize) -> Result<Vec<u8>, FilterError> {
    let mut out = Vec::new();
    let mut rest = input;
    while let Some((length, after)) = rest.split_first() {
        let length = usize::from(*length);
        match length {
            128 => break,
            0..128 => {
                let (run, next) = after
                    .split_at_checked(length + 1)
                    .ok_or(FilterError::Damaged)?;
                out.extend_from_slice(run);
                rest = next;
            }
            _ => {
                let (byte, next) = after.split_first().ok_or(FilterError::Damaged)?;
                out.resize(out.len() + 257 - length, *byte);
                rest = next;
            }
        }
        if out.len() > limit {
            return Err(FilterError::OverLimit);
        }
    }
    Ok(out)
}

fn lzw(input: &[u8], early: bool, limit: usize) -> Result<Vec<u8>, FilterError> {
    const CLEAR: usize = 256;
    const END: usize = 257;
    let mut out: Vec<u8> = Vec::new();
    // The place in `out` of the text of each code from 258 up.
    let mut entries: Vec<(usize, usize)> = Vec::new();
    let mut previous: Option<(usize, usize)> = None;
    let (mut held, mut count, mut width) = (0u32, 0u32, 9u32);
    for byte in input {
        held = held << 8 | u32::from(*byte);
        count += 8;
        if count < width {
            continue;
        }
        count -= width;
        let code = (held >> count) as usize & ((1 << width) - 1);
        match code {
            CLEAR => {
                entries.clear();
                previous = None;
                width = 9;
                continue;
            }
            END => return Ok(out),
            _ => {}
        }
        let start = out.len();
        if let Ok(literal) = u8::try_from(code) {
            out.push(literal);
        } else if let Some((from, len)) = entries.get(code - 258).copied() {
            out.extend_from_within(from..from + len);
        } else if let (Some((from, len)), true) = (previous, code - 258 == entries.len()) {
            out.extend_from_within(from..from + len);
            let first = out.get(from).copied().ok_or(FilterError::Damaged)?;
            out.push(first);
        } else {
            return Err(FilterError::Damaged);
        }
        if out.len() > limit {
            return Err(FilterError::OverLimit);
        }
        if let Some((from, len)) = previous
            && entries.len() < 4096 - 258
        {
            entries.push((from, len + 1));
        }
        previous = Some((start, out.len() - start));
        width = match entries.len() + 258 + usize::from(early) {
            0..512 => 9,
            512..1024 => 10,
            1024..2048 => 11,
            _ => 12,
        };
    }
    Ok(out)
}

/// Undoes a PNG or a TIFF predictor.
fn predict(data: Vec<u8>, parameters: &Dict) -> Result<Vec<u8>, FilterError> {
    let field = |key: &str, default: usize| {
        parameters
            .get(key)
            .map_or(Some(default), Value::size)
            .filter(|value| *value > 0)
            .ok_or(FilterError::Damaged)
    };
    let predictor = field("Predictor", 1)?;
    if predictor == 1 {
        return Ok(data);
    }
    let colors = field("Colors", 1)?;
    let bits = field("BitsPerComponent", 8)?;
    let columns = field("Columns", 1)?;
    let row_bits = colors
        .checked_mul(bits)
        .and_then(|pixel| pixel.checked_mul(columns))
        .ok_or(FilterError::Damaged)?;
    let row_len = row_bits.div_ceil(8);
    let pixel_len = (colors * bits).div_ceil(8);
    if (predictor == 2 && !data.len().is_multiple_of(row_len))
        || ((10..=15).contains(&predictor) && !data.len().is_multiple_of(row_len + 1))
    {
        return Err(FilterError::Damaged);
    }
    match predictor {
        2 if bits == 8 => {
            let mut data = data;
            for row in data.chunks_mut(row_len) {
                for at in pixel_len..row.len() {
                    let left = row.get(at - pixel_len).copied().unwrap_or_default();
                    if let Some(byte) = row.get_mut(at) {
                        *byte = byte.wrapping_add(left);
                    }
                }
            }
            Ok(data)
        }
        10..=15 => png_rows(&data, row_len, pixel_len),
        other => Err(FilterError::Unsupported(format!("Predictor {other}"))),
    }
}

fn png_rows(data: &[u8], row_len: usize, pixel_len: usize) -> Result<Vec<u8>, FilterError> {
    let mut out = Vec::with_capacity(data.len());
    let mut above = vec![0u8; row_len.min(data.len())];
    for line in data.chunks(row_len + 1) {
        let Some((kind, encoded)) = line.split_first() else {
            break;
        };
        let mut row: Vec<u8> = Vec::with_capacity(encoded.len());
        for (at, byte) in encoded.iter().enumerate() {
            let before = |row: &[u8]| {
                at.checked_sub(pixel_len)
                    .and_then(|at| row.get(at))
                    .copied()
                    .unwrap_or_default()
            };
            let left = before(&row);
            let up = above.get(at).copied().unwrap_or_default();
            let guess = match kind {
                0 => 0,
                1 => left,
                2 => up,
                3 => ((u16::from(left) + u16::from(up)) / 2) as u8,
                4 => paeth(left, up, before(&above)),
                _ => return Err(FilterError::Damaged),
            };
            row.push(byte.wrapping_add(guess));
        }
        out.extend_from_slice(&row);
        above = row;
    }
    Ok(out)
}

fn paeth(left: u8, up: u8, corner: u8) -> u8 {
    let guess = i16::from(left) + i16::from(up) - i16::from(corner);
    let far = |byte: u8| (guess - i16::from(byte)).abs();
    if far(left) <= far(up) && far(left) <= far(corner) {
        left
    } else if far(up) <= far(corner) {
        up
    } else {
        corner
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dict(entries: &[(&str, f64)]) -> Dict {
        let entry = |(key, value): &(&str, f64)| ((*key).to_owned(), Value::Number(*value));
        Dict(entries.iter().map(entry).collect())
    }

    #[test]
    fn the_lzw_example_of_the_pdf_standard_expands() -> Result<(), FilterError> {
        let encoded = [0x80, 0x0b, 0x60, 0x50, 0x22, 0x0c, 0x0c, 0x85, 0x01];
        let out = run("LZWDecode", &Dict::default(), &encoded, 1 << 10)?;
        assert_eq!(out, [45, 45, 45, 45, 45, 65, 45, 45, 45, 66]);
        Ok(())
    }

    /// Encodes with codes that grow one step early, as the PDF default asks.
    fn lzw_encoded(data: &[u8]) -> Vec<u8> {
        let mut bits: Vec<bool> = Vec::new();
        let put = |bits: &mut Vec<bool>, code: usize, width: usize| {
            bits.extend((0..width).rev().map(|at| code >> at & 1 == 1));
        };
        let mut table: std::collections::HashMap<Vec<u8>, usize> = (0..=255u8)
            .map(|byte| (vec![byte], usize::from(byte)))
            .collect();
        let (mut next, mut width) = (258, 9);
        put(&mut bits, 256, width);
        let mut run: Vec<u8> = Vec::new();
        for byte in data {
            let mut longer = run.clone();
            longer.push(*byte);
            if table.contains_key(&longer) {
                run = longer;
                continue;
            }
            put(&mut bits, table[&run], width);
            table.insert(longer, next);
            next += 1;
            width = (usize::BITS - next.leading_zeros()).max(9) as usize;
            if next == 4095 {
                put(&mut bits, 256, width.min(12));
                table.retain(|text, _| text.len() == 1);
                (next, width) = (258, 9);
            }
            run = vec![*byte];
        }
        put(&mut bits, table[&run], width);
        put(&mut bits, 257, width);
        bits.chunks(8)
            .map(|byte| {
                byte.iter()
                    .enumerate()
                    .fold(0, |out, (at, bit)| out | u8::from(*bit) << (7 - at))
            })
            .collect()
    }

    #[test]
    fn lzw_codes_grow_to_twelve_bits() -> Result<(), FilterError> {
        let data: Vec<u8> = (0..40_000u32).map(|at| (at * at / 7 % 251) as u8).collect();
        let out = run("LZW", &Dict::default(), &lzw_encoded(&data), 1 << 20)?;
        assert!(out == data);
        Ok(())
    }

    #[test]
    fn ascii_filters_expand() -> Result<(), FilterError> {
        let plain = Dict::default();
        assert_eq!(
            run("A85", &plain, b"87cUR D]j7BEbo7~>", 99)?,
            b"Hello world"
        );
        assert_eq!(run("AHx", &plain, b"48 65 6C>junk", 99)?, b"Hel");
        assert_eq!(
            run("RL", &plain, &[1, b'a', b'b', 254, b'c', 128], 99)?,
            b"abccc"
        );
        Ok(())
    }

    #[test]
    fn a_png_predictor_is_undone() -> Result<(), FilterError> {
        let rows = [1, 10, 1, 1, 2, 1, 1, 1];
        let parameters = dict(&[("Predictor", 15.0), ("Columns", 3.0)]);
        assert_eq!(
            predict(rows.to_vec(), &parameters)?,
            [10, 11, 12, 11, 12, 13]
        );
        Ok(())
    }

    #[test]
    fn an_image_codec_is_not_expanded() {
        let error = run("DCTDecode", &Dict::default(), b"", 1);
        assert_eq!(error, Err(FilterError::Unsupported("DCTDecode".to_owned())));
    }
}
