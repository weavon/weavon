use crate::RefusalReason::{self, BudgetExceeded, InvalidPdf};
type Result<T> = std::result::Result<T, RefusalReason>;

struct Bits<'a> {
    data: &'a [u8],
    pos: usize,
}
impl Bits<'_> {
    fn read(&mut self, n: usize) -> Result<usize> {
        if self.pos + n > self.data.len() * 8 {
            return Err(InvalidPdf);
        }
        let mut value = 0;
        for i in 0..n {
            value |= usize::from((self.data[self.pos / 8] >> (self.pos % 8)) & 1) << i;
            self.pos += 1;
        }
        Ok(value)
    }
}
struct Codes {
    counts: [usize; 16],
    symbols: Vec<usize>,
}
impl Codes {
    fn new(lengths: &[usize]) -> Result<Self> {
        let mut counts = [0; 16];
        let mut symbols = Vec::new();
        let mut free = 1;
        for (bits, count) in counts.iter_mut().enumerate().skip(1) {
            for (id, n) in lengths.iter().enumerate() {
                if *n == bits {
                    symbols.push(id);
                    *count += 1;
                }
            }
            free *= 2;
            if *count > free {
                return Err(InvalidPdf);
            }
            free -= *count;
        }
        Ok(Self { counts, symbols })
    }
    fn next(&self, bits: &mut Bits) -> Result<usize> {
        let (mut code, mut first, mut offset) = (0, 0, 0);
        for count in &self.counts[1..] {
            code = code * 2 + bits.read(1)?;
            if code < first + count {
                return self
                    .symbols
                    .get(offset + code - first)
                    .copied()
                    .ok_or(InvalidPdf);
            }
            first = (first + count) * 2;
            offset += count;
        }
        Err(InvalidPdf)
    }
}
fn dynamic(bits: &mut Bits) -> Result<(Codes, Codes)> {
    let nl = bits.read(5)? + 257;
    let nd = bits.read(5)? + 1;
    let nc = bits.read(4)? + 4;
    if nl > 286 {
        return Err(InvalidPdf);
    }
    let order = [
        16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
    ];
    let mut lengths = [0; 19];
    for &i in &order[..nc] {
        lengths[i] = bits.read(3)?
    }
    let lengths = Codes::new(&lengths)?;
    let mut codes = Vec::new();
    while codes.len() < nl + nd {
        let (value, n) = match lengths.next(bits)? {
            16 => (*codes.last().ok_or(InvalidPdf)?, bits.read(2)? + 3),
            17 => (0, bits.read(3)? + 3),
            18 => (0, bits.read(7)? + 11),
            n => (n, 1),
        };
        codes.extend(std::iter::repeat_n(value, n));
    }
    if codes.len() != nl + nd || codes[256] == 0 {
        return Err(InvalidPdf);
    }
    Ok((Codes::new(&codes[..nl])?, Codes::new(&codes[nl..])?))
}

fn compressed(
    bits: &mut Bits,
    lit: &Codes,
    dist: &Codes,
    out: &mut Vec<u8>,
    limit: usize,
) -> Result<()> {
    const LEN: [usize; 29] = [
        3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115,
        131, 163, 195, 227, 258,
    ];
    loop {
        match lit.next(bits)? {
            256 => return Ok(()),
            c @ 0..=255 => {
                if out.len() >= limit {
                    return Err(BudgetExceeded);
                }
                out.push(c as u8)
            }
            c @ 257..=285 => {
                let i = c - 257;
                let n = LEN[i]
                    + bits.read(if i == 28 {
                        0
                    } else {
                        (i / 4).saturating_sub(1)
                    })?;
                let d = dist.next(bits)?;
                if d >= 30 {
                    return Err(InvalidPdf);
                }
                let e = (d / 2).saturating_sub(1);
                let distance = if d < 4 {
                    d + 1
                } else {
                    ((2 + d % 2) << e) + 1 + bits.read(e)?
                };
                if distance > out.len() {
                    return Err(InvalidPdf);
                }
                if out.len() + n > limit {
                    return Err(BudgetExceeded);
                }
                for _ in 0..n {
                    out.push(out[out.len() - distance])
                }
            }
            _ => return Err(InvalidPdf),
        }
    }
}
pub(super) fn decode(input: &[u8], limit: usize) -> Result<Vec<u8>> {
    if input.len() < 6
        || input[0] & 15 != 8
        || input[0] >> 4 > 7
        || input[1] & 32 != 0
        || !u16::from_be_bytes([input[0], input[1]]).is_multiple_of(31)
    {
        return Err(InvalidPdf);
    }
    let bytes = &input[..input.len() - 4];
    let mut bits = Bits {
        data: &bytes[2..],
        pos: 0,
    };
    let mut out = Vec::new();
    let mut lengths = [8; 288];
    lengths[144..256].fill(9);
    lengths[256..280].fill(7);
    let fixed = (Codes::new(&lengths)?, Codes::new(&[5; 32])?);
    for _ in 0..4096 {
        let last = bits.read(1)? == 1;
        match bits.read(2)? {
            0 => {
                bits.pos = bits.pos.div_ceil(8) * 8;
                let n = bits.read(16)?;
                if bits.read(16)? != 65535 - n {
                    return Err(InvalidPdf);
                }
                if out.len() + n > limit {
                    return Err(BudgetExceeded);
                }
                let start = bits.pos / 8;
                out.extend_from_slice(bits.data.get(start..start + n).ok_or(InvalidPdf)?);
                bits.pos += n * 8;
            }
            1 => compressed(&mut bits, &fixed.0, &fixed.1, &mut out, limit)?,
            2 => {
                let (lit, dist) = dynamic(&mut bits)?;
                compressed(&mut bits, &lit, &dist, &mut out, limit)?
            }
            _ => return Err(InvalidPdf),
        }
        if last {
            let (mut a, mut b) = (1u32, 0u32);
            for byte in &out {
                a = (a + u32::from(*byte)) % 65521;
                b = (b + a) % 65521
            }
            let trailer = &input[2 + bits.pos.div_ceil(8)..];
            let checksum = match trailer {
                [bytes @ .., b'\n'] if bytes.len() == 4 => bytes,
                _ => trailer,
            };
            if (b << 16 | a).to_be_bytes() != checksum {
                return Err(InvalidPdf);
            }
            return Ok(out);
        }
    }
    Err(BudgetExceeded)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fixed_codes_and_limit() {
        let stream = [120, 156, 75, 76, 28, 88, 0, 0, 57, 116, 48, 129];
        assert_eq!(decode(&stream, 128), Ok(vec![b'a'; 128]));
        assert_eq!(decode(&stream, 127), Err(BudgetExceeded));
        for n in 0..stream.len() {
            assert!(decode(&stream[..n], 128).is_err())
        }
    }
    #[test]
    fn stored_block_and_checksum() {
        let mut stream = [120, 1, 1, 3, 0, 252, 255, 97, 98, 99, 2, 77, 1, 39];
        assert_eq!(decode(&stream, 3), Ok(b"abc".to_vec()));
        stream[8] = 42;
        assert_eq!(decode(&stream, 3), Err(InvalidPdf))
    }
}
