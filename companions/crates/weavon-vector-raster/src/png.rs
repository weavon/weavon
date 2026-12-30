use super::*;
use weavon_base::deflate::{self, DeflateError, Encoding};

const fn crc_table() -> [u32; 256] {
    let mut table = [0; 256];
    let mut n = 0;
    while n < 256 {
        let mut v = n as u32;
        let mut i = 0;
        while i < 8 {
            v = if v & 1 == 0 {
                v >> 1
            } else {
                (v >> 1) ^ 0xedb88320
            };
            i += 1;
        }
        table[n] = v;
        n += 1;
    }
    table
}
const CRC: [u32; 256] = crc_table();
fn chunk(buf: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    buf.extend_from_slice(&(data.len() as u32).to_be_bytes());
    buf.extend_from_slice(kind);
    buf.extend_from_slice(data);
    let mut crc = u32::MAX;
    for &v in kind.iter().chain(data) {
        crc = (crc >> 8) ^ CRC[((crc as u8) ^ v) as usize];
    }
    buf.extend_from_slice(&(!crc).to_be_bytes());
}
fn paeth(a: u8, b: u8, c: u8) -> u8 {
    let x = i16::from(b) - i16::from(c);
    let y = i16::from(a) - i16::from(c);
    let (pa, pb, pc) = (x.abs(), y.abs(), (x + y).abs());
    if pa <= pb && pa <= pc {
        a
    } else if pb <= pc {
        b
    } else {
        c
    }
}
fn filter(row: &[u8], prev: &[u8], out: &mut [u8], scratch: &mut [u8]) {
    let mut best = usize::MAX;
    for kind in 0..=4 {
        let mut score = 0;
        for i in 0..row.len() {
            let a = if i >= 4 { row[i - 4] } else { 0 };
            let b = prev[i];
            let prediction = match kind {
                0 => 0,
                1 => a,
                2 => b,
                3 => ((u16::from(a) + u16::from(b)) / 2) as u8,
                _ => paeth(a, b, if i >= 4 { prev[i - 4] } else { 0 }),
            };
            let residual = row[i].wrapping_sub(prediction);
            scratch[i] = residual;
            score += usize::from((residual as i8).unsigned_abs());
        }
        if score < best {
            best = score;
            out[0] = kind;
            out[1..].copy_from_slice(scratch);
            if best == 0 {
                break;
            }
        }
    }
}
impl Canvas {
    /// Encode an 8-bit RGBA PNG. PNG stores straight channels.
    pub fn png(&self, f: &mut Fuel) -> Result<Vec<u8>> {
        if self.group_open() {
            return Err(Error::State);
        }
        let (w, h) = self.size();
        let stride = w as usize * 4;
        let mut filtered = sized((stride + 1) * h as usize, 0, f)?;
        let mut prev = sized(stride, 0, f)?;
        let mut row = sized(stride, 0, f)?;
        let mut scratch = sized(stride, 0, f)?;
        f.step(self.pixels().len() * 6)?;
        for (src, out) in self
            .pixels()
            .chunks_exact(stride)
            .zip(filtered.chunks_exact_mut(stride + 1))
        {
            for (p, q) in src
                .as_chunks::<4>()
                .0
                .iter()
                .zip(row.as_chunks_mut::<4>().0)
            {
                let a = u32::from(p[3]);
                if a == 255 || a == 0 {
                    q.copy_from_slice(p);
                } else {
                    for i in 0..3 {
                        q[i] = ((u32::from(p[i]) * 255 + a / 2) / a).min(255) as u8;
                    }
                    q[3] = p[3];
                }
            }
            filter(&row, &prev, out, &mut scratch);
            core::mem::swap(&mut row, &mut prev);
        }
        let z = deflate::encode_zlib(&filtered, Encoding::Fixed, f).map_err(|e| match e {
            DeflateError::Budget(b) => Error::Budget(b),
            _ => Error::Encoding,
        })?;
        let n = z.len().checked_add(57).ok_or(BudgetError::Overflow)?;
        f.step(n)?;
        let mut buf = Vec::new();
        try_reserve_exact(&mut buf, n, f)?;
        buf.extend_from_slice(b"\x89PNG\r\n\x1a\n");
        let mut header = [0; 13];
        header[..4].copy_from_slice(&w.to_be_bytes());
        header[4..8].copy_from_slice(&h.to_be_bytes());
        header[8] = 8;
        header[9] = 6;
        chunk(&mut buf, b"IHDR", &header);
        chunk(&mut buf, b"IDAT", &z);
        chunk(&mut buf, b"IEND", &[]);
        Ok(buf)
    }
}
