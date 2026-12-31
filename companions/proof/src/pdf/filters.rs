use super::*;
use weavon_brotli::{BrotliError, BrotliLimits, decode_to};

/// Follows a reference to its value.
type Look<'a, 'f> = &'f mut dyn FnMut(&'a [u8]) -> Result<&'a [u8]>;

/// The value of a key that takes one filter or an array of one.
pub(super) fn single<'a>(d: &'a [u8], key: &[u8], look: Look<'a, '_>) -> Result<Option<&'a [u8]>> {
    let Some(value) = get(d, key)? else {
        return Ok(None);
    };
    let mut value = look(value)?;
    if value.starts_with(b"[") {
        let mut t = Tokens(value);
        t.pop()?;
        value = look(t.value(0)?)?;
        if !t.take(b"]") {
            return Err(Unsupported);
        }
    }
    Ok((value != b"null").then_some(value))
}

/// `size` is the expected number of decoded bytes.
pub(super) fn flate(
    bytes: &[u8],
    size: usize,
    predictor: Predictor,
    limit: usize,
    f: &mut Fuel,
) -> Result<Vec<u8>> {
    let size = size.min(limit);
    f.reserve(size)?;
    let mut data = Vec::with_capacity(size);
    let mut input = inflate::Inflate::new(bytes)?;
    let mut ended = false;
    while !ended {
        let (size, space) = (data.len(), data.capacity());
        ended = input.read(&mut data, size + (64 << 10))?;
        f.reserve(data.capacity() - space)?;
        f.step(data.len() - size)?;
        if data.len() > limit {
            return Err(Limit);
        }
    }
    Ok(predictor.undo(data.into(), f)?.into_owned())
}

/// Decode a stream again and require the bytes of its transcript.
pub(super) fn brotli(bytes: &[u8], out: &[u8], limit: usize, f: &mut Fuel) -> Result<()> {
    let mut limits = BrotliLimits::for_pdf(bytes.len(), bytes.len(), limit).map_err(|_| Limit)?;
    limits.max_window_bits = 24;
    if out.len() > limits.max_output_bytes {
        return Err(Limit);
    }
    let mut tail = out;
    decode_to(bytes, limits, f, |chunk| {
        tail = tail.strip_prefix(chunk).ok_or(BrotliError::Writer)?;
        Ok(())
    })
    .map_err(|e| {
        if matches!(e, BrotliError::Budget(_)) {
            Limit
        } else {
            Invalid
        }
    })?;
    check(tail.is_empty())
}

/// The predictor of `/DecodeParms`, which both compressed filters share.
#[derive(Clone, Copy)]
pub(super) struct Predictor {
    kind: usize,
    colors: usize,
    bits: usize,
    columns: usize,
}

impl Predictor {
    pub fn of<'a>(dict: &'a [u8], look: Look<'a, '_>) -> Result<Self> {
        let params = single(dict, b"/DecodeParms", look)?;
        let mut value = |key: &[u8], default| {
            let found = params.map(|p| get(p, key)).transpose()?.flatten();
            found.map_or(Ok(default), |v| num(look(v)?))
        };
        let new = Self {
            kind: value(b"/Predictor", 1)?,
            colors: value(b"/Colors", 1)?,
            bits: value(b"/BitsPerComponent", 8)?,
            columns: value(b"/Columns", 1)?,
        };
        check(
            new.kind == 1
                || (1..=32).contains(&new.colors)
                    && matches!(new.bits, 1 | 2 | 4 | 8 | 16)
                    && (1..=1 << 24).contains(&new.columns),
        )?;
        Ok(new)
    }

    pub fn undo<'a>(self, data: Cow<'a, [u8]>, f: &mut Fuel) -> Result<Cow<'a, [u8]>> {
        let Self {
            kind: predictor,
            colors,
            bits,
            columns,
        } = self;
        if predictor == 1 {
            return Ok(data);
        }
        if matches!(data, Cow::Borrowed(_)) {
            f.reserve(data.len())?;
        }
        let mut data = data.into_owned();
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
            return Ok(data.into());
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
        Ok(data.into())
    }
}
