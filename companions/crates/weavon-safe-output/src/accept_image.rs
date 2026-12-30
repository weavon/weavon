use crate::{
    accept_jpeg::{Dimensions, jpeg},
    codec::{crc32, inflate},
    cursor::{Cursor, Error, Parse},
};
use weavon_base::{BoundedBuf, Fuel};

const GAMMA: [u8; 4] = 45455u32.to_be_bytes();
const COLORS: [u32; 8] = [31270, 32900, 64000, 33000, 30000, 60000, 15000, 6000];
const WHOLE: [(u32, u32, u32, u32); 1] = [(0, 0, 1, 1)];
const ADAM7: [(u32, u32, u32, u32); 7] = [
    (0, 0, 8, 8),
    (4, 0, 8, 8),
    (0, 4, 4, 8),
    (2, 0, 4, 4),
    (0, 2, 2, 4),
    (1, 0, 2, 2),
    (0, 1, 1, 2),
];

pub fn image(c: &mut Cursor<'_>, fuel: &mut Fuel, expected: Option<Dimensions>) -> Parse<()> {
    if c.eat(b"\x89PNG\r\n\x1a\n") {
        c.require(expected.is_none())?;
        png(c, fuel)
    } else {
        jpeg(c, fuel, expected)
    }
}

struct Header {
    width: u32,
    height: u32,
    depth: u32,
    color: u8,
    samples: u32,
    interlaced: bool,
}

impl Header {
    fn read(c: &mut Cursor<'_>) -> Parse<Self> {
        c.literal(b"\0\0\0\r")?;
        let start = c.pos();
        c.literal(b"IHDR")?;
        let (width, height) = (c.be32()?, c.be32()?);
        let [depth, color, compression, filter, interlace] = c.array()?;
        let samples = match (color, depth) {
            (0, 1 | 2 | 4 | 8 | 16) | (3, 1 | 2 | 4 | 8) => 1,
            (2, 8 | 16) => 3,
            (4, 8 | 16) => 2,
            (6, 8 | 16) => 4,
            _ => return Err(c.err()),
        };
        c.require((1..=65535).contains(&width) && (1..=65535).contains(&height))?;
        c.require([compression, filter] == [0, 0] && interlace <= 1)?;
        checksum(c, start)?;
        Ok(Self {
            width,
            height,
            depth: depth.into(),
            color,
            samples,
            interlaced: interlace == 1,
        })
    }

    fn passes(&self) -> impl Iterator<Item = (usize, u32)> {
        let passes: &[_] = if self.interlaced { &ADAM7 } else { &WHOLE };
        let used = passes
            .iter()
            .filter(|p| p.0 < self.width && p.1 < self.height);
        used.map(|&(x, y, dx, dy)| {
            let bits = (self.width - x).div_ceil(dx) * self.samples * self.depth;
            (bits as usize, (self.height - y).div_ceil(dy))
        })
    }

    fn pixels(&self, rows: &mut [u8], palette: usize) -> Option<()> {
        let mut rest = rows;
        for (bits, count) in self.passes() {
            let mut previous: &[u8] = &[];
            for _ in 0..count {
                let (row, tail) = rest.split_at_mut_checked(1 + bits.div_ceil(8))?;
                let (filter, row) = row.split_first_mut()?;
                if *filter > 4 {
                    return None;
                }
                rest = tail;
                if self.depth < 8 || self.color == 3 {
                    restore(*filter, row, previous);
                    let spare = (8 - bits % 8) % 8;
                    if row.last()? & ((1 << spare) - 1) != 0 {
                        return None;
                    }
                    if self.color == 3 && !indexed(row, self.depth, palette) {
                        return None;
                    }
                }
                previous = row;
            }
        }
        Some(())
    }
}

fn restore(filter: u8, row: &mut [u8], previous: &[u8]) {
    let (mut left, mut corner) = (0, 0);
    let above = previous.iter().copied().chain(core::iter::repeat(0));
    for (value, up) in row.iter_mut().zip(above) {
        let base = match filter {
            1 => left,
            2 => up,
            3 => left.midpoint(up),
            4 => {
                let (a, b, c) = (i16::from(left), i16::from(up), i16::from(corner));
                let (pa, pb, pc) = ((b - c).abs(), (a - c).abs(), (a + b - 2 * c).abs());
                match (pa <= pb && pa <= pc, pb <= pc) {
                    (true, _) => left,
                    (_, true) => up,
                    _ => corner,
                }
            }
            _ => 0,
        };
        *value = value.wrapping_add(base);
        (left, corner) = (*value, up);
    }
}

fn indexed(row: &[u8], depth: u32, palette: usize) -> bool {
    row.iter().all(|byte| {
        (0..8 / depth).all(|i| {
            let sample = (u32::from(*byte) >> (i * depth)) & ((1 << depth) - 1);
            (sample as usize) < palette
        })
    })
}

fn png(c: &mut Cursor<'_>, fuel: &mut Fuel) -> Parse<()> {
    let head = Header::read(c)?;
    let color = head.color;
    let mut seen = 0u16;
    let mut palette = 0;
    let mut data = BoundedBuf::new();
    let mut first_data = None;
    loop {
        let n = c.be32()? as usize;
        let start = c.pos();
        let tag = c.take(4)?;
        let payload = c.take(n)?;
        checksum(c, start)?;
        if tag == b"IEND" {
            c.require(n == 0 && !data.is_empty())?;
            break;
        }
        if tag == b"IDAT" {
            c.require(color != 3 || palette != 0)?;
            first_data.get_or_insert(start + 4);
            data.extend_from_slice(payload, fuel)?;
            continue;
        }
        c.require(first_data.is_none())?;
        let samples = || {
            let (pairs, _) = payload.as_chunks::<2>();
            let mut values = pairs.iter().map(|v| u32::from(u16::from_be_bytes(*v)));
            values.all(|v| v >> head.depth == 0)
        };
        let density = |v| v != [0; 4] && v < [128, 0, 0, 0];
        let words = || payload.as_chunks::<4>().0.iter().copied();
        let flag = match tag {
            b"PLTE"
                if !matches!(color, 0 | 4)
                    && (3..=768).contains(&n)
                    && n.is_multiple_of(3)
                    && seen & 6 == 0 =>
            {
                palette = n / 3;
                c.require(color != 3 || palette <= 1 << head.depth)?;
                1
            }
            b"tRNS"
                if matches!((color, n), (0, 2) | (2, 6)) && samples()
                    || color == 3 && (1..=palette).contains(&n) =>
            {
                2
            }
            b"bKGD"
                if matches!((color, n), (0 | 4, 2) | (2 | 6, 6)) && samples()
                    || color == 3 && matches!(payload,[x] if usize::from(*x)<palette) =>
            {
                4
            }
            b"sRGB" if palette == 0 && matches!(payload, [0..=3]) => 8,
            b"gAMA" if palette == 0 && payload == GAMMA => 16,
            b"cHRM" if palette == 0 && n == 32 && words().eq(COLORS.map(u32::to_be_bytes)) => 32,
            b"pHYs" if n == 9 && words().all(density) && payload.last() <= Some(&1) => 64,
            _ => return Err(Error::Syntax(start)),
        };
        c.require(seen & flag == 0)?;
        seen |= flag;
    }
    let at = first_data.ok_or(c.err())?;
    let sizes = head.passes();
    let sizes = sizes.map(|(bits, rows)| (1 + bits.div_ceil(8)) as u64 * u64::from(rows));
    let size = u32::try_from(sizes.sum::<u64>()).map_err(|_| Error::Syntax(at))? as usize;
    let mut rows = inflate(&data, true, Some(size), fuel).map_err(|e| e.at(at, false))?;
    fuel.step(rows.len())?;
    head.pixels(&mut rows, palette).ok_or(Error::Syntax(at))
}

fn checksum(c: &mut Cursor<'_>, start: usize) -> Parse<()> {
    let expected = crc32(c.since(start)?);
    let actual = c.be32()?;
    c.require(expected == actual)
}
