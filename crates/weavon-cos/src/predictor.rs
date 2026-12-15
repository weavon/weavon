use crate::error::CosError;
use crate::object::{CosValue, Dict};

/// A DeviceN colour space has at most 32 components, ISO 32000-1, Annex C.
const MAX_COLORS: i64 = 32;

struct Rows {
    colors: usize,
    bits: usize,
    columns: usize,
    row_bytes: usize,
    pixel_bytes: usize,
}

pub(crate) fn reverse(data: Vec<u8>, parms: Option<&Dict>) -> Result<Vec<u8>, CosError> {
    let Some(parms) = parms else {
        return Ok(data);
    };
    let int =
        |key: &[u8], default: i64| parms.get(key).and_then(CosValue::as_i64).unwrap_or(default);
    let predictor = int(b"Predictor", 1);
    if predictor == 1 {
        return Ok(data);
    }
    let rows = rows(
        int(b"Colors", 1),
        int(b"BitsPerComponent", 8),
        int(b"Columns", 1),
    )?;
    match predictor {
        2 => Ok(tiff(data, &rows)),
        10..=15 => png(&data, &rows),
        _ => Err(CosError::malformed(format!(
            "the predictor {predictor} is not valid"
        ))),
    }
}

fn rows(colors: i64, bits: i64, columns: i64) -> Result<Rows, CosError> {
    if !(1..=MAX_COLORS).contains(&colors) || ![1, 2, 4, 8, 16].contains(&bits) || columns < 1 {
        return Err(CosError::malformed(
            "the predictor parameters are not valid",
        ));
    }
    let pixel_bits = (colors * bits) as u64;
    let row_bytes = u64::try_from(columns)
        .ok()
        .and_then(|columns| columns.checked_mul(pixel_bits))
        .map(|row_bits| row_bits.div_ceil(8))
        .and_then(|row_bytes| usize::try_from(row_bytes).ok())
        .ok_or_else(|| CosError::malformed("a predictor row is too long"))?;
    Ok(Rows {
        colors: colors as usize,
        bits: bits as usize,
        columns: usize::try_from(columns).unwrap_or(usize::MAX),
        row_bytes,
        pixel_bytes: pixel_bits.div_ceil(8) as usize,
    })
}

fn png(data: &[u8], rows: &Rows) -> Result<Vec<u8>, CosError> {
    let step = rows.pixel_bytes;
    let mut out = Vec::with_capacity(data.len());
    let mut previous = Vec::new();
    for chunk in data.chunks(rows.row_bytes.saturating_add(1)) {
        let Some((&kind, row)) = chunk.split_first() else {
            break;
        };
        previous.resize(previous.len().max(row.len()), 0);
        let start = out.len();
        for (index, &byte) in row.iter().enumerate() {
            let left = index.checked_sub(step).map_or(0, |left| out[start + left]);
            let up = previous[index];
            let corner = index.checked_sub(step).map_or(0, |left| previous[left]);
            let predicted = match kind {
                0 => 0,
                1 => left,
                2 => up,
                3 => ((u16::from(left) + u16::from(up)) / 2) as u8,
                4 => paeth(left, up, corner),
                _ => {
                    return Err(CosError::malformed(format!(
                        "the PNG row filter {kind} is not valid"
                    )));
                }
            };
            out.push(byte.wrapping_add(predicted));
        }
        previous[..row.len()].copy_from_slice(&out[start..]);
    }
    Ok(out)
}

fn paeth(left: u8, up: u8, corner: u8) -> u8 {
    let estimate = i16::from(left) + i16::from(up) - i16::from(corner);
    let to_left = (estimate - i16::from(left)).abs();
    let to_up = (estimate - i16::from(up)).abs();
    let to_corner = (estimate - i16::from(corner)).abs();
    if to_left <= to_up && to_left <= to_corner {
        left
    } else if to_up <= to_corner {
        up
    } else {
        corner
    }
}

fn tiff(mut data: Vec<u8>, rows: &Rows) -> Vec<u8> {
    if rows.row_bytes == 0 {
        return data;
    }
    let colors = rows.colors;
    for row in data.chunks_mut(rows.row_bytes) {
        match rows.bits {
            8 => {
                for index in colors..row.len() {
                    row[index] = row[index].wrapping_add(row[index - colors]);
                }
            }
            16 => {
                let step = colors * 2;
                for index in (step..row.len().saturating_sub(1)).step_by(2) {
                    let left = u16::from_be_bytes([row[index - step], row[index - step + 1]]);
                    let value = u16::from_be_bytes([row[index], row[index + 1]]);
                    row[index..index + 2].copy_from_slice(&value.wrapping_add(left).to_be_bytes());
                }
            }
            bits => {
                let components = (row.len() * 8 / bits).min(rows.columns.saturating_mul(colors));
                for index in colors..components {
                    let sum = component(row, index, bits).wrapping_add(component(
                        row,
                        index - colors,
                        bits,
                    ));
                    set_component(row, index, bits, sum);
                }
            }
        }
    }
    data
}

/// Returns the component `index` of a row of components of `bits` bits,
/// with the first component in the high bits of the first byte.
fn component(row: &[u8], index: usize, bits: usize) -> u8 {
    let bit = index * bits;
    let shift = 8 - bits - bit % 8;
    row[bit / 8] >> shift & ((1 << bits) - 1)
}

fn set_component(row: &mut [u8], index: usize, bits: usize, value: u8) {
    let bit = index * bits;
    let shift = 8 - bits - bit % 8;
    let low = (1u8 << bits) - 1;
    let byte = &mut row[bit / 8];
    *byte = (*byte & !(low << shift)) | (value & low) << shift;
}
