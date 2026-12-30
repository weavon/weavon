use crate::cursor::{Cursor, Parse};
use weavon_base::{BoundedBuf, Fuel};

const ORDER: [usize; 19] = [
    16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
];

pub(crate) struct Huffman {
    counts: [u16; 16],
    symbols: [u16; 288],
}

impl Huffman {
    pub fn new(counts: [u16; 16], ranked: impl Iterator<Item = u16>) -> Self {
        let mut symbols = [0; 288];
        for (slot, symbol) in symbols.iter_mut().zip(ranked) {
            *slot = symbol;
        }
        Self { counts, symbols }
    }

    fn from_lengths(lengths: &[u8], sparse: bool) -> Option<Self> {
        let mut counts = [0; 16];
        for &n in lengths.iter().filter(|n| **n != 0) {
            *counts.get_mut(usize::from(n) - 1)? += 1;
        }
        let ranked = (1..=15).flat_map(|bits| {
            let row = lengths.iter().zip(0..);
            row.filter(move |(n, _)| **n == bits).map(|(_, i)| i)
        });
        let table = Self::new(counts, ranked);
        let used: u16 = counts.iter().sum();
        let lone = sparse && used <= 1 && counts.first() == Some(&used);
        (lone || table.free() == Some(0)).then_some(table)
    }

    pub fn free(&self) -> Option<u32> {
        self.counts
            .iter()
            .try_fold(1u32, |free, &n| (2 * free).checked_sub(n.into()))
    }

    pub fn decode(&self, mut bit: impl FnMut() -> Parse<usize>) -> Parse<Option<usize>> {
        let (mut code, mut index) = (0, 0);
        for &n in &self.counts {
            let n = usize::from(n);
            code = 2 * code + bit()?;
            if code < n {
                return Ok(self.symbols.get(index + code).map(|s| usize::from(*s)));
            }
            code -= n;
            index += n;
        }
        Ok(None)
    }
}

struct Bits<'a> {
    input: Cursor<'a>,
    hold: u32,
    count: u32,
}

impl Bits<'_> {
    fn bits(&mut self, n: u32) -> Parse<usize> {
        while self.count < n {
            self.hold |= u32::from(self.input.byte()?) << self.count;
            self.count += 8;
        }
        let value = self.hold & ((1 << n) - 1);
        self.hold >>= n;
        self.count -= n;
        Ok(value as usize)
    }
    fn align(&mut self) -> Parse<()> {
        self.count = 0;
        self.input.require(self.hold == 0)
    }
    fn symbol(&mut self, table: &Huffman) -> Parse<usize> {
        table.decode(|| self.bits(1))?.ok_or(self.input.err())
    }
    fn scaled(&mut self, symbol: usize, step: usize) -> Parse<usize> {
        let extra = (symbol / step).saturating_sub(1);
        let base = symbol - step * extra;
        Ok((base << extra) + self.bits(extra as u32)?)
    }

    fn tables(&mut self, dynamic: bool) -> Parse<(Huffman, Huffman)> {
        let mut lengths = [8; 320];
        let (mut literals, mut distances) = (288, 32);
        if dynamic {
            literals = self.bits(5)? + 257;
            distances = self.bits(5)? + 1;
            let count = self.bits(4)? + 4;
            self.input.require(literals <= 286 && distances <= 30)?;
            let mut widths = [0; 19];
            for &slot in ORDER.iter().take(count) {
                let width = self.bits(3)? as u8;
                *widths.get_mut(slot).ok_or(self.input.err())? = width;
            }
            let codes = Huffman::from_lengths(&widths, false).ok_or(self.input.err())?;
            let (mut at, mut last) = (0, None);
            while at < literals + distances {
                let (value, repeat) = match self.symbol(&codes)? {
                    16 => (last.ok_or(self.input.err())?, 3 + self.bits(2)?),
                    17 => (0, 3 + self.bits(3)?),
                    18 => (0, 11 + self.bits(7)?),
                    n => (n as u8, 1),
                };
                self.input.require(at + repeat <= literals + distances)?;
                let run = lengths.get_mut(at..at + repeat);
                run.unwrap_or_default().fill(value);
                last = Some(value);
                at += repeat;
            }
        } else {
            lengths.iter_mut().skip(144).take(112).for_each(|n| *n = 9);
            lengths.iter_mut().skip(256).take(24).for_each(|n| *n = 7);
            lengths.iter_mut().skip(288).for_each(|n| *n = 5);
        }
        let (left, rest) = lengths.split_at(literals);
        let right = rest.get(..distances).unwrap_or_default();
        let literals = Huffman::from_lengths(left, false).ok_or(self.input.err())?;
        let distances = Huffman::from_lengths(right, true).ok_or(self.input.err())?;
        Ok((literals, distances))
    }
}

pub(crate) fn inflate(
    data: &[u8],
    zlib: bool,
    size: Option<usize>,
    fuel: &mut Fuel,
) -> Parse<BoundedBuf> {
    let mut b = Bits {
        input: Cursor::new(data),
        hold: 0,
        count: 0,
    };
    let mut window = 32768;
    if zlib {
        let [method, flags] = b.input.array()?;
        let header = u16::from_be_bytes([method, flags]);
        b.input
            .require(method & 15 == 8 && method < 128 && flags & 32 == 0 && header % 31 == 0)?;
        window = 256 << (method >> 4);
    }
    let mut out = BoundedBuf::new();
    if let Some(size) = size {
        b.input.require(size / 1032 <= data.len())?;
        out.try_reserve_exact(size, fuel)?;
    }
    let limit = size.unwrap_or(usize::MAX);
    loop {
        let start = out.len();
        let last = b.bits(1)? == 1;
        let kind = b.bits(2)?;
        if kind == 0 {
            b.align()?;
            let len = b.input.le16()?;
            let check = b.input.le16()?;
            b.input
                .require(len == !check && usize::from(len) <= limit - start)?;
            out.extend_from_slice(b.input.take(len.into())?, fuel)?;
        } else {
            b.input.require(kind < 3)?;
            fuel.step(320)?;
            let (literals, distances) = b.tables(kind == 2)?;
            loop {
                let len = match b.symbol(&literals)? {
                    256 => break,
                    285 => 258,
                    code @ 257..285 => match 3 + b.scaled(code - 257, 4)? {
                        258 => return Err(b.input.err()),
                        len => len,
                    },
                    byte => {
                        b.input.require(byte < 256 && out.len() < limit)?;
                        fuel.step(1)?;
                        out.push(byte as u8, fuel)?;
                        continue;
                    }
                };
                let code = b.symbol(&distances)?;
                b.input.require(code < 30)?;
                let distance = 1 + b.scaled(code, 2)?;
                let from = out.len().checked_sub(distance);
                let from = from.ok_or(b.input.err())?;
                b.input
                    .require(distance <= window && len <= limit - out.len())?;
                fuel.step(len)?;
                for i in from..from + len {
                    let byte = out.get(i).copied().unwrap_or_default();
                    out.push(byte, fuel)?;
                }
            }
        }
        if last {
            break;
        }
        b.input.require(out.len() > start)?;
    }
    b.align()?;
    if zlib {
        fuel.step(out.len())?;
        let sum = b.input.be32()?;
        b.input.require(sum == adler32(&out))?;
    }
    b.input
        .require(b.input.rest().is_empty() && size.is_none_or(|n| n == out.len()))?;
    Ok(out)
}

fn adler32(bytes: &[u8]) -> u32 {
    let (mut a, mut b) = (1, 0);
    for &byte in bytes {
        a = (a + u32::from(byte)) % 65521;
        b = (b + a) % 65521;
    }
    b << 16 | a
}

pub(crate) fn crc32(bytes: &[u8]) -> u32 {
    let mut v = u32::MAX;
    for &x in bytes {
        v ^= u32::from(x);
        for _ in 0..8 {
            v = (v >> 1) ^ (0xedb88320 & 0u32.wrapping_sub(v & 1));
        }
    }
    !v
}
