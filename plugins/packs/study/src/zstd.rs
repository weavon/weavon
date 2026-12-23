//! A decoder for the Zstandard format (RFC 8878), which a new Anki package
//! uses for its collection. The decoder does not use the checksum of the
//! content, because the ZIP archive has a checksum of the same data.

use weavon_plugin_kit::work::Work;
use weavon_plugin_sdk::Failure;

use crate::grow;

type Result<T> = std::result::Result<T, Failure>;

const MAGIC: u32 = 0xFD2F_B528;
/// The magic numbers of skippable frames differ in the last four bits.
const SKIPPABLE: u32 = 0x184D_2A50;
const MAX_BLOCK: usize = 128 << 10;
const MAX_HUFFMAN_BITS: u32 = 11;
/// There is a symbol for each value of a byte, and the data has no weight for
/// the last symbol.
const MAX_WEIGHTS: usize = 255;
/// Before it decompresses a frame, the reader takes memory for the size in the
/// header, but at most this number of times the compressed data. The size can be
/// false.
const TRUSTED_RATIO: usize = 16;

/// The measured fuel of a frame or a block with no data.
const UNITS_PER_BLOCK: u64 = 450;
/// The measured fuel to make the largest tables of one compressed block.
const UNITS_PER_TABLES: u64 = 170_000;
/// The measured fuel of a sequence that uses no bits. Four literals of one bit
/// use less.
const UNITS_PER_STEP: u64 = 1_100;
const LITERALS_PER_STEP: usize = 4;
/// Common data has more than this number of bytes for each step.
const BYTES_PER_STEP: usize = 2;

const LITERAL_LENGTHS: Code = Code {
    max_accuracy: 9,
    default: Default {
        accuracy: 6,
        counts: &[
            4, 3, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 1, 1, 1, 2, 2, 2, 2, 2, 2, 2, 2, 2, 3, 2, 1, 1,
            1, 1, 1, -1, -1, -1, -1,
        ],
    },
    max_symbol: 35,
};
const OFFSETS: Code = Code {
    max_accuracy: 8,
    default: Default {
        accuracy: 5,
        counts: &[
            1, 1, 1, 1, 1, 1, 2, 2, 2, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, -1, -1, -1, -1,
            -1,
        ],
    },
    max_symbol: 31,
};
const MATCH_LENGTHS: Code = Code {
    max_accuracy: 9,
    default: Default {
        accuracy: 6,
        counts: &[
            1, 4, 3, 2, 2, 2, 2, 2, 2, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1,
            1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, -1, -1, -1, -1, -1, -1, -1,
        ],
    },
    max_symbol: 52,
};

/// The extra bits of each literal length code from 16. The first value of a
/// code is the sum of the ranges before it.
const LITERAL_LENGTH_BITS: [u8; 20] = [
    1, 1, 1, 1, 2, 2, 3, 3, 4, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16,
];
/// The extra bits of each match length code from 32.
const MATCH_LENGTH_BITS: [u8; 21] = [
    1, 1, 1, 1, 2, 2, 3, 3, 4, 4, 5, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16,
];

struct Default {
    accuracy: u32,
    counts: &'static [i16],
}

struct Code {
    max_accuracy: u32,
    default: Default,
    max_symbol: usize,
}

struct Bytes<'a>(&'a [u8]);

impl<'a> Bytes<'a> {
    fn take(&mut self, len: usize) -> Result<&'a [u8]> {
        let (taken, rest) = self.0.split_at_checked(len).ok_or(Failure::Malformed)?;
        self.0 = rest;
        Ok(taken)
    }

    fn number(&mut self, len: usize) -> Result<u64> {
        let bytes = self.take(len)?.iter().rev();
        Ok(bytes.fold(0, |value, byte| value << 8 | u64::from(*byte)))
    }

    fn byte(&mut self) -> Result<u8> {
        self.take(1).map(|bytes| bytes.iter().sum())
    }
}

/// Reads bits from the end of a byte sequence to its start.
struct Bits<'a> {
    bytes: &'a [u8],
    /// The bits that are not read. Below zero, the reader gave zeros that
    /// the sequence does not have.
    left: i64,
}

impl<'a> Bits<'a> {
    fn new(bytes: &'a [u8]) -> Result<Self> {
        let last = *bytes.last().ok_or(Failure::Malformed)?;
        // The highest set bit of the last byte marks the end.
        let end = last.checked_ilog2().ok_or(Failure::Malformed)?;
        Ok(Bits {
            bytes,
            left: (bytes.len() as i64 - 1) * 8 + i64::from(end),
        })
    }

    /// The next `count` bits, 32 or less. After the start of the sequence
    /// the bits are zero.
    fn peek(&self, count: u32) -> u64 {
        let low = self.left - i64::from(count);
        let first = low.div_euclid(8);
        let word = match usize::try_from(first) {
            Ok(first) if first + 8 <= self.bytes.len() => {
                let bytes = self.bytes.get(first..).and_then(<[u8]>::first_chunk);
                bytes.map_or(0, |bytes| u64::from_le_bytes(*bytes))
            }
            _ => (0..8).fold(0, |word, at| {
                let byte = usize::try_from(first + at).ok();
                let byte = byte.and_then(|byte| self.bytes.get(byte));
                word | u64::from(byte.copied().unwrap_or(0)) << (8 * at)
            }),
        };
        word >> low.rem_euclid(8) & ((1 << count) - 1)
    }

    fn read(&mut self, count: u32) -> u64 {
        let value = self.peek(count);
        self.left -= i64::from(count);
        value
    }
}

#[derive(Clone, Copy, std::default::Default)]
struct State {
    symbol: u8,
    bits: u8,
    base: u16,
}

/// The table of a finite state entropy code.
#[derive(Clone)]
struct Fse {
    states: Vec<State>,
    accuracy: u32,
}

impl Fse {
    fn single(symbol: u8) -> Self {
        Fse {
            states: vec![State {
                symbol,
                ..State::default()
            }],
            accuracy: 0,
        }
    }

    fn new(accuracy: u32, counts: &[i16]) -> Result<Self> {
        let size = 1_usize << accuracy;
        let mut states = vec![State::default(); size];
        let mut free = size;
        for (symbol, _) in counts.iter().enumerate().filter(|(_, count)| **count == -1) {
            free = free.checked_sub(1).ok_or(Failure::Malformed)?;
            if let Some(state) = states.get_mut(free) {
                state.symbol = symbol as u8;
            }
        }
        let step = (size >> 1) + (size >> 3) + 3;
        let mut at = 0;
        for (symbol, &count) in counts.iter().enumerate() {
            for _ in 0..count {
                if let Some(state) = states.get_mut(at) {
                    state.symbol = symbol as u8;
                }
                loop {
                    at = (at + step) & (size - 1);
                    if at < free {
                        break;
                    }
                }
            }
        }
        let mut next: Vec<u32> = counts.iter().map(|&count| count.max(1) as u32).collect();
        for state in &mut states {
            let next = next.get_mut(usize::from(state.symbol));
            let next = next.ok_or(Failure::Malformed)?;
            let bits = accuracy - next.ilog2().min(accuracy);
            state.bits = bits as u8;
            state.base = ((*next << bits) - size as u32) as u16;
            *next += 1;
        }
        Ok(Fse { states, accuracy })
    }

    fn read(bytes: &mut Bytes<'_>, max_accuracy: u32, max_symbol: usize) -> Result<Self> {
        let mut at = 0;
        let mut bits = |count: u32, take: u32| -> Result<u32> {
            let first = at / 8;
            let word = (0..4).fold(0, |word, byte| {
                let byte = u32::from(bytes.0.get(first + byte).copied().unwrap_or(0)) << (8 * byte);
                word | byte
            });
            let value = word >> (at % 8) & ((1 << count) - 1);
            at += take as usize;
            if at > bytes.0.len() * 8 {
                return Err(Failure::Malformed);
            }
            Ok(value)
        };
        let accuracy = bits(4, 4)? + 5;
        if accuracy > max_accuracy {
            return Err(Failure::Malformed);
        }
        let mut left = 1_i32 << accuracy;
        let mut counts: Vec<i16> = Vec::new();
        while left > 0 {
            // A value has all bits, or one bit less when it is small.
            let max = left as u32 + 1;
            let width = max.ilog2() + 1;
            let small = (1 << width) - 1 - max;
            let half = 1 << (width - 1);
            let peeked = bits(width, 0)?;
            let value = if peeked & (half - 1) < small {
                bits(width - 1, width - 1)?
            } else {
                bits(width, width)?;
                if peeked >= half {
                    peeked - small
                } else {
                    peeked
                }
            };
            let count = value as i32 - 1;
            left -= count.abs();
            counts.push(count as i16);
            if count == 0 {
                loop {
                    let zeros = bits(2, 2)?;
                    counts.resize(counts.len() + zeros as usize, 0);
                    if zeros < 3 {
                        break;
                    }
                }
            }
            if counts.len() > max_symbol + 1 {
                return Err(Failure::Malformed);
            }
        }
        if left != 0 {
            return Err(Failure::Malformed);
        }
        bytes.take(at.div_ceil(8))?;
        Fse::new(accuracy, &counts)
    }

    fn state(&self, at: usize) -> State {
        self.states.get(at).copied().unwrap_or_default()
    }
}

struct Huffman {
    entries: Vec<(u8, u8)>,
    max_bits: u32,
}

impl Huffman {
    fn read(bytes: &mut Bytes<'_>) -> Result<Self> {
        let head = usize::from(bytes.byte()?);
        let mut weights = Vec::new();
        if head >= 128 {
            let count = head - 127;
            for byte in bytes.take(count.div_ceil(2))? {
                weights.extend([byte >> 4, byte & 15]);
            }
            weights.truncate(count);
        } else {
            let mut bytes = Bytes(bytes.take(head)?);
            let table = Fse::read(&mut bytes, 6, 255)?;
            let mut bits = Bits::new(bytes.0)?;
            let mut states = [
                bits.read(table.accuracy) as usize,
                bits.read(table.accuracy) as usize,
            ];
            if bits.left < 0 {
                return Err(Failure::Malformed);
            }
            'weights: loop {
                for turn in [0, 1] {
                    if weights.len() == MAX_WEIGHTS {
                        return Err(Failure::Malformed);
                    }
                    let state = table.state(states[turn]);
                    weights.push(state.symbol);
                    states[turn] = usize::from(state.base) + bits.read(state.bits.into()) as usize;
                    if bits.left < 0 {
                        weights.push(table.state(states[1 - turn]).symbol);
                        break 'weights;
                    }
                }
            }
        }
        Huffman::new(weights)
    }

    /// Makes the table from the weights of all symbols but the last.
    fn new(mut weights: Vec<u8>) -> Result<Self> {
        let is_large = |&weight: &u8| u32::from(weight) > MAX_HUFFMAN_BITS;
        if weights.len() > MAX_WEIGHTS || weights.iter().any(is_large) {
            return Err(Failure::Malformed);
        }
        let sizes = weights.iter().filter(|&&weight| weight > 0);
        let sum: usize = sizes.map(|&weight| 1 << (weight - 1)).sum();
        let max_bits = sum.checked_ilog2().ok_or(Failure::Malformed)? + 1;
        let rest = (1_usize << max_bits) - sum;
        if max_bits > MAX_HUFFMAN_BITS || !rest.is_power_of_two() {
            return Err(Failure::Malformed);
        }
        weights.push(rest.ilog2() as u8 + 1);
        let mut entries = Vec::with_capacity(1 << max_bits);
        for weight in 1..=max_bits as u8 {
            let symbols = weights.iter().enumerate();
            for (symbol, _) in symbols.filter(|(_, found)| **found == weight) {
                let entry = (symbol as u8, max_bits as u8 + 1 - weight);
                entries.resize(entries.len() + (1 << (weight - 1)), entry);
            }
        }
        Ok(Huffman { entries, max_bits })
    }

    fn decode(&self, stream: &[u8], count: usize, out: &mut Vec<u8>) -> Result<()> {
        let mut bits = Bits::new(stream)?;
        for _ in 0..count {
            let entry = self.entries.get(bits.peek(self.max_bits) as usize);
            let &(symbol, len) = entry.ok_or(Failure::Malformed)?;
            bits.left -= i64::from(len);
            out.push(symbol);
        }
        if bits.left == 0 {
            Ok(())
        } else {
            Err(Failure::Malformed)
        }
    }
}

struct Content {
    bytes: Vec<u8>,
    cap: usize,
    /// The length after the current frame, or `cap` when the frame does not tell
    /// its size.
    expected: usize,
    work: Work,
    stored_left: usize,
    free_steps: usize,
}

impl Content {
    fn len(&self) -> usize {
        self.bytes.len()
    }

    fn spend_steps(&mut self, steps: usize) -> Result<()> {
        let explained = steps.min(self.free_steps);
        self.free_steps -= explained;
        self.work.spend(steps - explained, UNITS_PER_STEP)
    }

    fn reserve(&mut self, len: usize) -> Result<()> {
        if len > self.cap - self.len() {
            return Err(Failure::Limit);
        }
        grow(&mut self.bytes, len, self.expected)
    }

    fn extend(&mut self, bytes: &[u8]) -> Result<()> {
        self.reserve(bytes.len())?;
        self.bytes.extend_from_slice(bytes);
        Ok(())
    }

    fn repeat(&mut self, byte: u8, len: usize) -> Result<()> {
        self.reserve(len)?;
        self.bytes.resize(self.len() + len, byte);
        Ok(())
    }

    /// Copies `len` bytes from the distance `offset`. The copy can read
    /// bytes that it wrote.
    fn copy_match(&mut self, offset: usize, len: usize) -> Result<()> {
        self.reserve(len)?;
        let start = self.len() - offset;
        let mut left = len;
        while left > 0 {
            let count = left.min(self.len() - start);
            self.bytes.extend_from_within(start..start + count);
            left -= count;
        }
        Ok(())
    }
}

struct Frame {
    /// The output before the frame, which its matches cannot use.
    start: usize,
    huffman: Option<Huffman>,
    tables: [Option<Fse>; 3],
    offsets: [usize; 3],
    literals: Vec<u8>,
}

/// Decompresses the frames of `bytes`, which has `stored_len` bytes in its
/// archive.
pub(crate) fn decompress(
    bytes: &[u8],
    cap: usize,
    stored_len: usize,
    work: &Work,
) -> Result<Vec<u8>> {
    let mut bytes = Bytes(bytes);
    let mut out = Content {
        bytes: Vec::new(),
        cap,
        expected: cap,
        work: work.clone(),
        stored_left: stored_len,
        free_steps: 0,
    };
    while !bytes.0.is_empty() {
        work.spend(1, UNITS_PER_BLOCK)?;
        let magic = bytes.number(4)? as u32;
        if magic & !15 == SKIPPABLE {
            let len = bytes.number(4)?;
            bytes.take(usize::try_from(len).map_err(|_| Failure::Malformed)?)?;
        } else if magic == MAGIC {
            frame(&mut bytes, &mut out)?;
        } else {
            return Err(Failure::Malformed);
        }
    }
    Ok(out.bytes)
}

fn frame(bytes: &mut Bytes<'_>, out: &mut Content) -> Result<()> {
    let descriptor = bytes.byte()?;
    let is_single = descriptor & 0x20 != 0;
    if descriptor & 8 != 0 {
        return Err(Failure::Malformed);
    }
    if !is_single {
        bytes.take(1)?;
    }
    let dictionary = bytes.number([0, 1, 2, 4][usize::from(descriptor & 3)])?;
    if dictionary != 0 {
        return Err(Failure::Malformed);
    }
    let size = match (descriptor >> 6, is_single) {
        (0, false) => None,
        (0, true) => Some(bytes.number(1)?),
        (1, _) => Some(bytes.number(2)? + 256),
        (2, _) => Some(bytes.number(4)?),
        _ => Some(bytes.number(8)?),
    };
    let left = out.cap - out.len();
    let size = match size.map(usize::try_from) {
        Some(Ok(size)) if size <= left => Some(size),
        Some(_) => return Err(Failure::Limit),
        None => None,
    };
    out.expected = out.len() + size.unwrap_or(left);
    let trusted = bytes.0.len().saturating_mul(TRUSTED_RATIO);
    grow(&mut out.bytes, size.unwrap_or(0).min(trusted), 0)?;
    let mut frame = Frame {
        start: out.len(),
        huffman: None,
        tables: [None, None, None],
        offsets: [1, 4, 8],
        literals: Vec::new(),
    };
    loop {
        out.work.spend(1, UNITS_PER_BLOCK)?;
        let head = bytes.number(3)? as usize;
        let len = head >> 3;
        if len > MAX_BLOCK {
            return Err(Failure::Malformed);
        }
        match head >> 1 & 3 {
            0 => out.extend(bytes.take(len)?)?,
            1 => out.repeat(bytes.byte()?, len)?,
            2 => {
                let stored = len.min(out.stored_left);
                out.stored_left -= stored;
                out.free_steps += stored / BYTES_PER_STEP;
                frame.block(Bytes(bytes.take(len)?), out)?;
            }
            _ => return Err(Failure::Malformed),
        }
        if head & 1 != 0 {
            break;
        }
    }
    if size.is_some_and(|size| size != out.len() - frame.start) {
        return Err(Failure::Malformed);
    }
    if descriptor & 4 != 0 {
        bytes.take(4)?;
    }
    Ok(())
}

impl Frame {
    fn block(&mut self, mut bytes: Bytes<'_>, out: &mut Content) -> Result<()> {
        out.work.spend(1, UNITS_PER_TABLES)?;
        self.read_literals(&mut bytes, out)?;
        let count = match usize::from(bytes.byte()?) {
            few @ 0..128 => few,
            255 => bytes.number(2)? as usize + 0x7F00,
            high => (high - 128) << 8 | usize::from(bytes.byte()?),
        };
        if count == 0 {
            return out.extend(&self.literals);
        }
        out.spend_steps(count)?;
        let modes = bytes.byte()?;
        let [lengths, offsets, matches] = &mut self.tables;
        let lengths = LITERAL_LENGTHS.table(modes >> 6, &mut bytes, lengths)?;
        let offsets = OFFSETS.table(modes >> 4 & 3, &mut bytes, offsets)?;
        let matches = MATCH_LENGTHS.table(modes >> 2 & 3, &mut bytes, matches)?;

        let mut bits = Bits::new(bytes.0)?;
        let mut length_at = bits.read(lengths.accuracy) as usize;
        let mut offset_at = bits.read(offsets.accuracy) as usize;
        let mut match_at = bits.read(matches.accuracy) as usize;
        let mut literals = Bytes(&self.literals);
        let block_start = out.len();
        for left in (0..count).rev() {
            let length_state = lengths.state(length_at);
            let offset_state = offsets.state(offset_at);
            let match_state = matches.state(match_at);
            let offset_bits = u32::from(offset_state.symbol);
            let offset = (1 << offset_bits) + bits.read(offset_bits);
            let match_len = 3 + value(match_state.symbol, 32, &MATCH_LENGTH_BITS, &mut bits);
            let literal_len = value(length_state.symbol, 16, &LITERAL_LENGTH_BITS, &mut bits);
            if left > 0 {
                let mut next =
                    |state: State| usize::from(state.base) + bits.read(state.bits.into()) as usize;
                length_at = next(length_state);
                match_at = next(match_state);
                offset_at = next(offset_state);
            }
            if bits.left < 0 {
                return Err(Failure::Malformed);
            }
            out.extend(literals.take(literal_len)?)?;
            let offset = next_offset(&mut self.offsets, offset, literal_len)?;
            if offset > out.len() - self.start || out.len() - block_start > MAX_BLOCK {
                return Err(Failure::Malformed);
            }
            out.copy_match(offset, match_len)?;
        }
        if bits.left != 0 {
            return Err(Failure::Malformed);
        }
        out.extend(literals.0)
    }

    fn reserve_literals(&mut self, len: usize) -> Result<()> {
        if len > MAX_BLOCK {
            return Err(Failure::Malformed);
        }
        grow(&mut self.literals, len, len)
    }

    fn read_literals(&mut self, bytes: &mut Bytes<'_>, out: &mut Content) -> Result<()> {
        let first = usize::from(*bytes.0.first().ok_or(Failure::Malformed)?);
        let kind = first & 3;
        let form = first >> 2 & 3;
        self.literals.clear();
        if kind < 2 {
            let (head, shift) = [(1, 3), (2, 4), (1, 3), (3, 4)][form];
            let len = bytes.number(head)? as usize >> shift;
            self.reserve_literals(len)?;
            if kind == 0 {
                self.literals.extend_from_slice(bytes.take(len)?);
            } else {
                self.literals.resize(len, bytes.byte()?);
            }
            return Ok(());
        }
        let (head, width) = [(3, 10), (3, 10), (4, 14), (5, 18)][form];
        let sizes = bytes.number(head)? >> 4;
        let mask = (1 << width) - 1;
        let len = (sizes & mask) as usize;
        let mut body = Bytes(bytes.take((sizes >> width & mask) as usize)?);
        self.reserve_literals(len)?;
        out.spend_steps(len / LITERALS_PER_STEP)?;
        if kind == 2 {
            self.huffman = Some(Huffman::read(&mut body)?);
        }
        let huffman = self.huffman.as_ref().ok_or(Failure::Malformed)?;
        if form == 0 {
            return huffman.decode(body.0, len, &mut self.literals);
        }
        let mut streams = [0; 3];
        for stream in &mut streams {
            *stream = body.number(2)? as usize;
        }
        let part = len.div_ceil(4);
        for stream in streams {
            huffman.decode(body.take(stream)?, part, &mut self.literals)?;
        }
        let last = len.checked_sub(3 * part).ok_or(Failure::Malformed)?;
        huffman.decode(body.0, last, &mut self.literals)
    }
}

impl Code {
    fn table<'t>(
        &self,
        mode: u8,
        bytes: &mut Bytes<'_>,
        last: &'t mut Option<Fse>,
    ) -> Result<&'t Fse> {
        let table = match mode {
            0 => Fse::new(self.default.accuracy, self.default.counts)?,
            1 => {
                let symbol = bytes.byte()?;
                if usize::from(symbol) > self.max_symbol {
                    return Err(Failure::Malformed);
                }
                Fse::single(symbol)
            }
            2 => Fse::read(bytes, self.max_accuracy, self.max_symbol)?,
            _ => return last.as_ref().ok_or(Failure::Malformed),
        };
        Ok(last.insert(table))
    }
}

/// The value of a length code. A code below `direct` is its own value.
fn value(code: u8, direct: u8, extra: &[u8], bits: &mut Bits<'_>) -> usize {
    let Some(at) = code.checked_sub(direct) else {
        return code.into();
    };
    let (before, rest) = extra.split_at(usize::from(at).min(extra.len()));
    let start: usize = before.iter().map(|&bits| 1 << bits).sum();
    let count = rest.first().copied().unwrap_or(0);
    usize::from(direct) + start + bits.read(count.into()) as usize
}

/// The distance of a match. The values 1 to 3 name one of the last three
/// distances.
fn next_offset(last: &mut [usize; 3], value: u64, literal_len: usize) -> Result<usize> {
    let [first, second, third] = *last;
    let repeat = if value > 3 {
        3
    } else {
        value as usize - usize::from(literal_len > 0)
    };
    let offset = match (value > 3, repeat) {
        (true, _) => usize::try_from(value - 3).map_err(|_| Failure::Malformed)?,
        (false, 0) => return Ok(first),
        (false, 1) => second,
        (false, 2) => third,
        (false, _) => first.checked_sub(1).ok_or(Failure::Malformed)?,
    };
    if offset == 0 {
        return Err(Failure::Malformed);
    }
    *last = if value <= 3 && repeat == 1 {
        [offset, first, third]
    } else {
        [offset, first, second]
    };
    Ok(offset)
}
