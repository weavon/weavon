//! A zlib decoder that hands over its output in pieces.
use super::*;

/// The most bytes that a match can reach back.
pub const WINDOW: usize = 32 << 10;
/// Codes up to this length need one table lookup.
const SHORT: u32 = 9;
const LENGTH: [u16; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131,
    163, 195, 227, 258,
];
const DISTANCE: [u16; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
    2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
];
const ORDER: [usize; 19] = [
    16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
];

struct Bits<'a> {
    data: &'a [u8],
    at: usize,
    held: u64,
    count: u32,
}

impl<'a> Bits<'a> {
    /// Hold at least 56 bits, or all that remain.
    fn fill(&mut self) {
        while self.count <= 56
            && let Some(&byte) = self.data.get(self.at)
        {
            self.held |= u64::from(byte) << self.count;
            self.count += 8;
            self.at += 1;
        }
    }
    fn take(&mut self, n: u32) -> Result<usize> {
        self.count = self.count.checked_sub(n).ok_or(Invalid)?;
        let value = self.held & ((1 << n) - 1);
        self.held >>= n;
        Ok(value as usize)
    }
    fn read(&mut self, n: u32) -> Result<usize> {
        self.fill();
        self.take(n)
    }
    /// Drop the rest of a byte and return the bytes after it.
    fn align(&mut self) -> &'a [u8] {
        self.at -= self.count as usize / 8;
        (self.held, self.count) = (0, 0);
        &self.data[self.at..]
    }
}

struct Tree {
    /// The symbol and the length of each short code, by the next bits of the input.
    short: [(u16, u8); 1 << SHORT],
    counts: [usize; 16],
    symbols: [u16; 288],
}

impl Tree {
    /// `partial` accepts the incomplete trees of a block with at most one code.
    fn new(lengths: &[u8], partial: bool) -> Result<Self> {
        let mut counts = [0; 16];
        for &n in lengths {
            counts[usize::from(n)] += 1;
        }
        counts[0] = 0;
        let used: usize = counts.iter().sum();
        let (mut free, mut code, mut start) = (1usize, 0, 0);
        let (mut codes, mut starts) = ([0; 16], [0; 16]);
        for bits in 1..=15 {
            free = (free * 2).checked_sub(counts[bits]).ok_or(Invalid)?;
            code = (code + counts[bits - 1]) * 2;
            (codes[bits], starts[bits]) = (code, start);
            start += counts[bits];
        }
        check(free == 0 || partial && used <= 1 && counts[1] == used)?;
        let mut tree = Self {
            short: [(0, 0); 1 << SHORT],
            counts,
            symbols: [0; 288],
        };
        for (symbol, &bits) in (0..).zip(lengths).filter(|x| *x.1 != 0) {
            let n = usize::from(bits);
            tree.symbols[starts[n]] = symbol;
            starts[n] += 1;
            if u32::from(bits) <= SHORT {
                // The input holds the first bit of a code in its lowest bit.
                let first = (codes[n] as u16).reverse_bits() >> (16 - bits);
                for slot in tree.short[usize::from(first)..]
                    .iter_mut()
                    .step_by(1 << bits)
                {
                    *slot = (symbol, bits);
                }
            }
            codes[n] += 1;
        }
        Ok(tree)
    }

    fn symbol(&self, input: &mut Bits<'_>) -> Result<usize> {
        let (symbol, bits) = self.short[(input.held & ((1 << SHORT) - 1)) as usize];
        if bits != 0 {
            input.take(bits.into())?;
            return Ok(symbol.into());
        }
        let (mut code, mut start) = (0, 0);
        for &count in &self.counts[1..] {
            code = code * 2 + input.take(1)?;
            if code < count {
                return Ok(self.symbols[start + code].into());
            }
            code -= count;
            start += count;
        }
        Err(Invalid)
    }
}

enum Block {
    Header,
    Stored(usize),
    Coded(Box<[Tree; 2]>),
}

pub struct Inflate<'a> {
    input: Bits<'a>,
    window: usize,
    block: Block,
    last: bool,
    produced: usize,
}

impl<'a> Inflate<'a> {
    pub fn new(data: &'a [u8]) -> Result<Self> {
        // Some writers do not compress an empty stream.
        let empty = data.is_empty().then_some(&[0x78, 1]);
        let &[method, flags] = empty.or(data.first_chunk()).ok_or(Invalid)?;
        check(
            method & 15 == 8
                && method >> 4 <= 7
                && flags & 32 == 0
                && u16::from_be_bytes([method, flags]).is_multiple_of(31),
        )?;
        Ok(Self {
            input: Bits {
                data,
                at: 2,
                held: 0,
                count: 0,
            },
            window: 256 << (method >> 4),
            block: Block::Header,
            last: data.is_empty(),
            produced: 0,
        })
    }

    /// Append to `out` until it holds `goal` bytes, and tell whether the data ended.
    /// The last [`WINDOW`] bytes of the earlier output must still be in `out`.
    ///
    /// Nothing reads the checksum, because PDF viewers also show a stream with a wrong
    /// one.
    pub fn read(&mut self, out: &mut Vec<u8>, goal: usize) -> Result<bool> {
        let mut ended = false;
        while out.len() < goal && !ended {
            match &mut self.block {
                Block::Header if self.last => ended = true,
                Block::Header => self.block = self.header()?,
                Block::Stored(left) => {
                    let n = (*left).min(goal - out.len());
                    let bytes = self.input.data[self.input.at..].get(..n).ok_or(Invalid)?;
                    out.extend_from_slice(bytes);
                    self.input.at += n;
                    self.produced += n;
                    *left -= n;
                    if *left == 0 {
                        self.block = Block::Header;
                    }
                }
                Block::Coded(_) => self.matches(out, goal)?,
            }
        }
        Ok(ended)
    }

    /// An inline image ends after the final block and the four checksum bytes.
    pub fn inline_length(mut self, samples: Option<usize>, f: &mut Fuel) -> Result<usize> {
        check(!self.input.data.is_empty())?;
        let capacity = 2 * WINDOW + usize::from(LENGTH[LENGTH.len() - 1]);
        f.reserve(capacity)?;
        let mut out = Vec::with_capacity(capacity);
        let mut boundary = None;
        loop {
            let start = out.len();
            let mut goal = 2 * WINDOW;
            if let Some(n) = samples
                && self.produced < n
            {
                goal = goal.min(start.saturating_add(n - self.produced));
            }
            let ended = self.read(&mut out, goal)?;
            if boundary.is_none() && samples.is_some_and(|n| self.produced >= n) {
                // Exclude whole bytes still in the bit reader's lookahead.
                boundary = Some(self.input.at - self.input.count as usize / 8);
            }
            f.step(out.len() - start)?;
            if self.produced > index::DECODED_BYTES {
                return Err(Limit);
            }
            if ended {
                self.input.align();
                let end = self.input.at.checked_add(4).ok_or(Invalid)?;
                if let Some(start) = boundary {
                    // A later block can hold bytes without any output. The checksum is harmless.
                    let surplus = self.input.data.get(start..end - 4).ok_or(Invalid)?;
                    check(!surplus.windows(2).any(|pair| pair == b"EI"))?;
                }
                return Ok(end);
            }
            out.drain(..out.len().saturating_sub(WINDOW));
        }
    }

    fn header(&mut self) -> Result<Block> {
        let input = &mut self.input;
        self.last = input.read(1)? == 1;
        match input.take(2)? {
            0 => {
                let sizes = input.align().first_chunk::<4>().ok_or(Invalid)?;
                let size = u16::from_le_bytes([sizes[0], sizes[1]]);
                check(size == !u16::from_le_bytes([sizes[2], sizes[3]]))?;
                input.at += 4;
                Ok(match size {
                    0 => Block::Header,
                    n => Block::Stored(n.into()),
                })
            }
            1 => {
                let mut widths = [8; 288];
                widths[144..256].fill(9);
                widths[256..280].fill(7);
                let trees = [Tree::new(&widths, false)?, Tree::new(&[5; 32], false)?];
                Ok(Block::Coded(trees.into()))
            }
            2 => Ok(Block::Coded(dynamic(input)?.into())),
            _ => Err(Invalid),
        }
    }

    /// Decode the literals and the matches of one block until `out` reaches `goal`.
    fn matches(&mut self, out: &mut Vec<u8>, goal: usize) -> Result<()> {
        let Block::Coded(trees) = &self.block else {
            return Err(Invalid);
        };
        let (input, base) = (&mut self.input, out.len());
        let mut ended = false;
        while out.len() < goal && !ended {
            input.fill();
            match trees[0].symbol(input)? {
                byte @ 0..=255 => out.push(byte as u8),
                256 => ended = true,
                symbol => {
                    let i = symbol - 257;
                    let extra = if (8..28).contains(&i) {
                        i as u32 / 4 - 1
                    } else {
                        0
                    };
                    let n = usize::from(*LENGTH.get(i).ok_or(Invalid)?) + input.take(extra)?;
                    let j = trees[1].symbol(input)?;
                    let near = usize::from(*DISTANCE.get(j).ok_or(Invalid)?);
                    let back = near + input.take((j as u32 / 2).saturating_sub(1))?;
                    let made = self.produced + out.len() - base;
                    check(back <= self.window && back <= made)?;
                    let from = out.len() - back;
                    if back >= n {
                        out.extend_from_within(from..from + n);
                    } else {
                        (from..from + n).for_each(|k| out.push(out[k]));
                    }
                }
            }
        }
        self.produced += out.len() - base;
        if ended {
            self.block = Block::Header;
        }
        Ok(())
    }
}

/// Read the two trees of a dynamic block.
fn dynamic(input: &mut Bits<'_>) -> Result<[Tree; 2]> {
    let (literals, offsets) = (input.read(5)? + 257, input.take(5)? + 1);
    let codes = input.take(4)? + 4;
    check(literals <= 286 && offsets <= 30)?;
    let mut widths = [0; 19];
    for &i in &ORDER[..codes] {
        widths[i] = input.read(3)? as u8;
    }
    let tree = Tree::new(&widths, false)?;
    let mut lengths = [0; 316];
    let (mut at, total) = (0, literals + offsets);
    while at < total {
        input.fill();
        let (value, n) = match tree.symbol(input)? {
            16 => {
                let before = at.checked_sub(1).ok_or(Invalid)?;
                (lengths[before], 3 + input.take(2)?)
            }
            17 => (0, 3 + input.take(3)?),
            18 => (0, 11 + input.take(7)?),
            value => (value as u8, 1),
        };
        lengths[..total]
            .get_mut(at..at + n)
            .ok_or(Invalid)?
            .fill(value);
        at += n;
    }
    check(lengths[256] != 0)?;
    let (literals, offsets) = lengths[..total].split_at(literals);
    Ok([Tree::new(literals, true)?, Tree::new(offsets, true)?])
}

#[cfg(test)]
mod tests {
    use super::*;
    use weavon_base::deflate::{Encoding, Trailing, decode_zlib, encode_zlib};

    fn fuel() -> Fuel {
        Fuel::new(1 << 30, 1 << 40, 32)
    }

    fn pieces(data: &[u8], piece: usize) -> Result<Vec<u8>> {
        let (mut input, mut all, mut out) = (Inflate::new(data)?, Vec::new(), Vec::new());
        let mut ended = false;
        while !ended {
            let old = out.len();
            ended = input.read(&mut out, old + piece)?;
            all.extend_from_slice(&out[old..]);
            out.drain(..out.len().saturating_sub(WINDOW));
        }
        Ok(all)
    }

    fn adler(data: &[u8]) -> [u8; 4] {
        let sums = data.iter().fold((1, 0), |(a, b), &byte| {
            let a = (a + u32::from(byte)) % 65521;
            (a, (b + a) % 65521)
        });
        (sums.1 << 16 | sums.0).to_be_bytes()
    }

    #[test]
    fn pieces_join_to_what_the_base_decoder_returns() {
        let mut seed = 7u32;
        let mut random = || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            seed >> 16
        };
        let mut data = Vec::new();
        while data.len() < 150_000 {
            match random() % 4 {
                0 => data.extend((0..random() % 40).map(|_| random() as u8)),
                1 => data.extend(vec![random() as u8; random() as usize % 700]),
                2 => data.extend(b"BT /F1 9.96 Tf 72 700 Td [(ab) -250 (c)] TJ ET\n"),
                _ => {
                    let back = random() as usize % (data.len() + 1);
                    let end = data.len().min(back + 300);
                    data.extend_from_within(back..end);
                }
            }
        }
        for (mode, data) in [
            (Encoding::Stored, &data[..]),
            (Encoding::Fixed, &data[..]),
            (Encoding::Fixed, &data[..40]),
            (Encoding::Fixed, b""),
        ] {
            let packed = encode_zlib(data, mode, &mut fuel()).unwrap();
            for piece in [1, 777, 65_536, 1 << 20] {
                assert!(pieces(&packed, piece).unwrap() == data);
            }
            assert!(pieces(&[&packed[..], b"\r\n"].concat(), 777).is_ok());
        }
        let packed = encode_zlib(&data[..3000], Encoding::Fixed, &mut fuel()).unwrap();
        for i in 0..packed.len() {
            let mut changed = packed.clone();
            changed[i] ^= 1 << (random() % 8);
            let found = pieces(&changed, 777).ok();
            // The base decoder needs the checksum of the bytes that it should find.
            let end = packed.len() - 4;
            changed[end..].copy_from_slice(&adler(found.as_deref().unwrap_or_default()));
            let base = decode_zlib(&changed, Trailing::AllowPdfLf, &mut fuel()).ok();
            assert!(base.is_none() || found == base, "byte {i}");
            // Only the checksum may be cut.
            let whole = i >= end;
            let cut = pieces(&packed[..i], 777).ok();
            let left = if i == 0 {
                Some(&[][..])
            } else {
                whole.then_some(&data[..3000])
            };
            assert!(cut.as_deref() == left, "byte {i}");
        }
    }
}
