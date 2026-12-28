use super::DeflateError::{self, *};
use crate::{BoundedBuf, Fuel};
use alloc::vec::Vec;

type Result<T> = core::result::Result<T, DeflateError>;

/// The bytes that can follow a zlib stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trailing {
    /// No byte.
    Strict,
    /// One line feed after a correct Adler-32 checksum, as PDF writers add.
    AllowPdfLf,
}

/// The kind of blocks that an encoder writes. Each kind costs one step for
/// each input byte, and at least one step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Encoding {
    /// Blocks without compression.
    Stored,
    /// The shortest of a stored, a fixed and a dynamic block. Three or more
    /// bytes cost 4,096 more steps for the setup. Longer input also pays for
    /// chain probes, the trees and the match and token buffers.
    Fixed,
}

mod encoder;

const LENGTH: [usize; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131,
    163, 195, 227, 258,
];
const LENGTH_BITS: [u8; 29] = [
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
];
const DISTANCE: [usize; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
    2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
];
const DISTANCE_BITS: [u8; 30] = [
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13,
    13,
];

fn adler(data: &[u8]) -> [u8; 4] {
    let (mut a, mut b) = (1u32, 0u32);
    for chunk in data.chunks(5552) {
        for &byte in chunk {
            a += u32::from(byte);
            b += a;
        }
        a %= 65521;
        b %= 65521;
    }
    (b << 16 | a).to_be_bytes()
}

struct Bits<'a> {
    data: &'a [u8],
    bits: u32,
    count: u8,
}

impl<'a> Bits<'a> {
    fn read(&mut self, n: u8) -> Result<usize> {
        while self.count < n {
            let (&byte, rest) = self.data.split_first().ok_or(Truncated)?;
            self.bits |= u32::from(byte) << self.count;
            self.count += 8;
            self.data = rest;
        }
        let value = self.bits & ((1 << n) - 1);
        self.bits >>= n;
        self.count -= n;
        Ok(value as usize)
    }
    fn stored(&mut self) -> Result<&'a [u8]> {
        self.bits = 0;
        self.count = 0;
        let len = self.read(16)?;
        if self.read(16)? ^ len != 0xffff {
            return Err(Block);
        }
        let (data, rest) = self.data.split_at_checked(len).ok_or(Truncated)?;
        self.data = rest;
        Ok(data)
    }
}

struct Tree {
    counts: [usize; 16],
    symbols: [u16; 288],
}

#[derive(PartialEq)]
enum Alphabet {
    Code,
    Literal,
    Offset,
}

impl Tree {
    fn new(lengths: &[u8], kind: Alphabet) -> Result<Self> {
        let mut counts = [0; 16];
        for &n in lengths {
            counts[n as usize] += 1;
        }
        let used = lengths.len() - counts[0];
        let mut free = 1usize;
        let mut offsets = [0; 16];
        let mut start = 0;
        for bits in 1..=15 {
            free = (free * 2).checked_sub(counts[bits]).ok_or(Huffman)?;
            offsets[bits] = start;
            start += counts[bits];
        }
        if free != 0
            && !(kind == Alphabet::Offset && used == 0)
            && !(kind != Alphabet::Code && used == 1 && counts[1] == 1)
        {
            return Err(Huffman);
        }
        let mut symbols = [0; 288];
        for (symbol, &len) in lengths.iter().enumerate() {
            if len != 0 {
                let i = &mut offsets[len as usize];
                symbols[*i] = symbol as u16;
                *i += 1;
            }
        }
        Ok(Self { counts, symbols })
    }
    fn symbol(&self, input: &mut Bits<'_>) -> Result<usize> {
        let mut offset = 0;
        let mut code = 0;
        for &count in &self.counts[1..] {
            code = code * 2 + input.read(1)?;
            if code < count {
                return Ok(self.symbols[offset + code] as usize);
            }
            code -= count;
            offset += count;
        }
        Err(Huffman)
    }
}

fn fixed() -> [u8; 288] {
    let mut widths = [8; 288];
    widths[144..256].fill(9);
    widths[256..280].fill(7);
    widths
}

fn fixed_trees() -> Result<(Tree, Tree)> {
    Ok((
        Tree::new(&fixed(), Alphabet::Literal)?,
        Tree::new(&[5; 32], Alphabet::Offset)?,
    ))
}

const ORDER: [usize; 19] = [
    16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
];

fn dynamic(input: &mut Bits<'_>, fuel: &mut Fuel) -> Result<(Tree, Tree)> {
    let literals = input.read(5)? + 257;
    let offsets = input.read(5)? + 1;
    let codes = input.read(4)? + 4;
    if literals > 286 || offsets > 30 {
        return Err(Huffman);
    }
    let total = literals + offsets;
    fuel.step(total + codes)?;
    let mut code_lengths = [0; 19];
    for &i in &ORDER[..codes] {
        code_lengths[i] = input.read(3)? as u8;
    }
    let tree = Tree::new(&code_lengths, Alphabet::Code)?;
    let mut lengths = [0; 316];
    let mut pos = 0;
    while pos < total {
        let (value, n) = match tree.symbol(input)? {
            value @ 0..=15 => (value as u8, 1),
            16 if pos != 0 => (lengths[pos - 1], 3 + input.read(2)?),
            17 => (0, 3 + input.read(3)?),
            18 => (0, 11 + input.read(7)?),
            _ => return Err(Huffman),
        };
        if pos + n > total {
            return Err(Huffman);
        }
        lengths[pos..pos + n].fill(value);
        pos += n;
    }
    if lengths[256] == 0 {
        return Err(Huffman);
    }
    Ok((
        Tree::new(&lengths[..literals], Alphabet::Literal)?,
        Tree::new(&lengths[literals..total], Alphabet::Offset)?,
    ))
}

fn compressed(
    input: &mut Bits<'_>,
    out: &mut BoundedBuf,
    window: usize,
    trees: &(Tree, Tree),
    fuel: &mut Fuel,
) -> Result<()> {
    loop {
        fuel.step(1)?;
        match trees.0.symbol(input)? {
            byte @ 0..=255 => out.push(byte as u8, fuel)?,
            256 => return Ok(()),
            symbol @ 257..=285 => {
                let i = symbol - 257;
                let len = LENGTH[i] + input.read(LENGTH_BITS[i])?;
                let j = trees.1.symbol(input)?;
                if j >= DISTANCE.len() {
                    return Err(Distance);
                }
                let back = DISTANCE[j] + input.read(DISTANCE_BITS[j])?;
                if back > window || back > out.len() {
                    return Err(Distance);
                }
                fuel.step(len)?;
                let start = out.len();
                out.extend_zeroed(len, fuel)?;
                for i in start..out.len() {
                    out[i] = out[i - back];
                }
            }
            _ => return Err(Huffman),
        }
    }
}

fn inflate<'a>(data: &'a [u8], window: usize, fuel: &mut Fuel) -> Result<(Vec<u8>, &'a [u8])> {
    let mut input = Bits {
        data,
        bits: 0,
        count: 0,
    };
    let mut out = BoundedBuf::new();
    loop {
        fuel.step(1)?;
        let last = input.read(1)?;
        match input.read(2)? {
            0 => {
                let bytes = input.stored()?;
                fuel.step(bytes.len())?;
                out.extend_from_slice(bytes, fuel)?;
            }
            1 => {
                fuel.step(320)?;
                compressed(&mut input, &mut out, window, &fixed_trees()?, fuel)?;
            }
            2 => {
                let trees = dynamic(&mut input, fuel)?;
                compressed(&mut input, &mut out, window, &trees, fuel)?;
            }
            _ => return Err(Block),
        }
        if last != 0 {
            return Ok((out.into_vec(), input.data));
        }
    }
}

/// Decodes exactly one raw Deflate stream.
pub fn decode_raw(data: &[u8], fuel: &mut Fuel) -> Result<Vec<u8>> {
    let (bytes, rest) = inflate(data, 32768, fuel)?;
    if !rest.is_empty() {
        return Err(TrailingData);
    }
    Ok(bytes)
}

/// Decodes one zlib stream. It checks the header, the window, the Adler-32
/// checksum and the end of the input.
pub fn decode_zlib(data: &[u8], policy: Trailing, fuel: &mut Fuel) -> Result<Vec<u8>> {
    let (&[cmf, flg], data) = data.split_first_chunk::<2>().ok_or(Truncated)?;
    if cmf & 15 != 8 || cmf >> 4 > 7 || flg & 32 != 0 || u16::from_be_bytes([cmf, flg]) % 31 != 0 {
        return Err(Header);
    }
    let (bytes, tail) = inflate(data, 1 << (8 + (cmf >> 4)), fuel)?;
    let (sum, rest) = tail.split_first_chunk::<4>().ok_or(Truncated)?;
    if *sum != adler(&bytes) {
        return Err(Checksum);
    }
    if !(rest.is_empty() || policy == Trailing::AllowPdfLf && rest == b"\n") {
        return Err(TrailingData);
    }
    Ok(bytes)
}

/// Encodes `data` as one raw Deflate stream.
pub fn encode_raw(data: &[u8], mode: Encoding, fuel: &mut Fuel) -> Result<Vec<u8>> {
    encoder::encode(data, mode, false, fuel)
}

/// Encodes `data` as one zlib stream.
pub fn encode_zlib(data: &[u8], mode: Encoding, fuel: &mut Fuel) -> Result<Vec<u8>> {
    encoder::encode(data, mode, true, fuel)
}
