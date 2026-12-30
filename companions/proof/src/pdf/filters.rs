use super::*;
use weavon_base::deflate::DeflateError;

pub(super) fn single<'a>(d: &'a [u8], key: &[u8]) -> Result<Option<&'a [u8]>> {
    let Some(mut value) = get(d, key)? else {
        return Ok(None);
    };
    if value.starts_with(b"[") {
        let mut t = Tokens(value);
        t.pop()?;
        value = t.value(0)?;
        if !t.take(b"]") {
            return Err(Unsupported);
        }
    }
    Ok((value != b"null").then_some(value))
}

pub(super) fn flate(bytes: &[u8], dict: &[u8], remaining: usize, f: &mut Fuel) -> Result<Vec<u8>> {
    let mut local = Fuel::new(f.bytes_left().min(remaining), f.steps_left(), 32);
    let (space, steps) = (local.bytes_left(), local.steps_left());
    let result = decode_zlib(bytes, Trailing::AllowPdfLf, &mut local);
    f.reserve(space - local.bytes_left())?;
    f.step(steps - local.steps_left())?;
    let mut data = result.map_err(|e| {
        if matches!(e, DeflateError::Budget(_)) {
            Limit
        } else {
            Invalid
        }
    })?;
    let Some(params) = single(dict, b"/DecodeParms")? else {
        return Ok(data);
    };
    let value = |k: &[u8], default| get(params, k)?.map_or(Ok(default), num);
    let predictor = value(b"/Predictor", 1)?;
    if predictor == 1 {
        return Ok(data);
    }
    let colors = value(b"/Colors", 1)?;
    let bits = value(b"/BitsPerComponent", 8)?;
    let columns = value(b"/Columns", 1)?;
    check(
        (1..=32).contains(&colors)
            && matches!(bits, 1 | 2 | 4 | 8 | 16)
            && (1..=1 << 24).contains(&columns),
    )?;
    let stride = (colors * bits).div_ceil(8);
    let row = (columns * colors * bits).div_ceil(8);
    f.step(data.len() * 8)?;
    if predictor == 2 {
        check(data.len().is_multiple_of(row))?;
        for line in data.chunks_exact_mut(row) {
            match bits {
                16 => {
                    for i in (stride..row).step_by(2) {
                        let read = |n: usize| u16::from_be_bytes([line[n], line[n + 1]]);
                        let v = read(i).wrapping_add(read(i - stride));
                        line[i..i + 2].copy_from_slice(&v.to_be_bytes());
                    }
                }
                8 => {
                    for i in stride..row {
                        line[i] = line[i].wrapping_add(line[i - stride]);
                    }
                }
                _ => {
                    for i in colors..columns * colors {
                        let mask = (1u8 << bits) - 1;
                        let shift = |n: usize| 8 - bits - n * bits % 8;
                        let read = |n: usize| (line[n * bits / 8] >> shift(n)) & mask;
                        let sample = (read(i) + read(i - colors)) & mask;
                        let byte = &mut line[i * bits / 8];
                        *byte = (*byte & !(mask << shift(i))) | (sample << shift(i));
                    }
                }
            }
        }
        return Ok(data);
    }
    check((10..=15).contains(&predictor) && data.len().is_multiple_of(row + 1))?;
    let mut dest = 0;
    for start in (0..data.len()).step_by(row + 1) {
        let kind = data[start];
        for column in 0..row {
            let left = if column >= stride {
                data[dest - stride]
            } else {
                0
            };
            let up = if dest >= row { data[dest - row] } else { 0 };
            let corner = if column >= stride && dest >= row {
                data[dest - row - stride]
            } else {
                0
            };
            let add = match kind {
                0 => 0,
                1 => left,
                2 => up,
                3 => ((u16::from(left) + u16::from(up)) / 2) as u8,
                4 => {
                    let p = i16::from(left) + i16::from(up) - i16::from(corner);
                    let dist = |x| p.abs_diff(i16::from(x));
                    if dist(left) <= dist(up) && dist(left) <= dist(corner) {
                        left
                    } else if dist(up) <= dist(corner) {
                        up
                    } else {
                        corner
                    }
                }
                _ => return Err(Invalid),
            };
            data[dest] = data[start + 1 + column].wrapping_add(add);
            dest += 1;
        }
    }
    data.truncate(dest);
    Ok(data)
}
