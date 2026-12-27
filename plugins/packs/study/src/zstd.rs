//! A decoder for the Zstandard format (RFC 8878), which a new Anki package
//! uses for its collection. The decoder does not use the checksum of the
//! content, because the ZIP archive has a checksum of the compressed data.

use weavon_plugin_kit::deflate::copy_match;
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
const UNITS_PER_BLOCK: u64 = 800;
/// The measured fuel to make the largest Huffman table of a block.
const UNITS_PER_HUFFMAN_TABLE: u64 = 115_000;
/// The measured fuel to make the three largest tables for the sequences of a
/// block.
const UNITS_PER_TABLES: u64 = 170_000;
/// The measured fuel of a sequence.
const UNITS_PER_SEQUENCE: u64 = 400;
/// The decoder takes the fuel for this number of sequences in one step.
const SEQUENCES: usize = 1 << 7;
/// The measured fuel to copy each part after the first of a match that is longer
/// than its distance.
const UNITS_PER_REPEAT: u64 = 60;
/// The measured fuel of a literal that has a Huffman code.
const UNITS_PER_LITERAL: u64 = 34;

const LITERAL_LENGTHS: Code = Code {
    max_accuracy: 9,
    default: Default {
        accuracy: 6,
        counts: &[
            4, 3, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 1, 1, 1, 2, 2, 2, 2, 2, 2, 2, 2, 2, 3, 2, 1, 1,
            1, 1, 1, -1, -1, -1, -1,
        ],
    },
    symbols: &ranges::<36>(&LITERAL_LENGTH_BITS),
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
    symbols: &ranges::<32>(&OFFSET_BITS),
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
    symbols: &ranges::<53>(&MATCH_LENGTH_BITS),
};

/// The extra bits of each literal length code from 16.
const LITERAL_LENGTH_BITS: [u8; 20] = [
    1, 1, 1, 1, 2, 2, 3, 3, 4, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16,
];
/// The extra bits of each match length code from 32.
const MATCH_LENGTH_BITS: [u8; 21] = [
    1, 1, 1, 1, 2, 2, 3, 3, 4, 4, 5, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16,
];

/// The extra bits of each offset code.
const OFFSET_BITS: [u8; 32] = {
    let mut bits = [0; 32];
    let mut code = 0;
    while code < bits.len() {
        bits[code] = code as u8;
        code += 1;
    }
    bits
};

/// Each symbol of the code for the weights of a Huffman table is a weight.
static WEIGHTS: [Range; 256] = ranges(&[]);

/// The values of a symbol.
#[derive(Clone, Copy, std::default::Default)]
struct Range {
    first: u32,
    bits: u8,
}

/// The ranges of `N` codes. The last codes have the extra bits `bits`, and each
/// code before them has one value.
const fn ranges<const N: usize>(bits: &[u8]) -> [Range; N] {
    let mut ranges = [Range { first: 0, bits: 0 }; N];
    let (mut code, mut first) = (0, 0_u32);
    while code < N {
        let bits = match (code + bits.len()).checked_sub(N) {
            Some(at) => bits[at],
            None => 0,
        };
        ranges[code] = Range { first, bits };
        first = first.wrapping_add(1 << bits);
        code += 1;
    }
    ranges
}

struct Default {
    accuracy: u8,
    counts: &'static [i16],
}

struct Code {
    max_accuracy: u8,
    default: Default,
    symbols: &'static [Range],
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
struct Bits {
    /// Eight zero bytes, and then the sequence.
    bytes: Vec<u8>,
    /// The position after the last bit that is not read.
    at: i64,
}

impl Bits {
    /// The position of the first bit of the sequence.
    const START: i64 = 64;

    fn new(bytes: &[u8]) -> Result<Self> {
        let last = *bytes.last().ok_or(Failure::Malformed)?;
        // The highest set bit of the last byte marks the end.
        let end = last.checked_ilog2().ok_or(Failure::Malformed)?;
        Ok(Bits {
            bytes: [&[0; 8], bytes].concat(),
            at: Self::START + (bytes.len() as i64 - 1) * 8 + i64::from(end),
        })
    }

    /// The next 57 or more bits. Before the start of the sequence the bits are
    /// zero.
    #[inline(always)]
    fn peek(&self) -> Word {
        let start = (self.at - 57) >> 3;
        let bytes = self.bytes.get(start as usize..);
        let word = bytes.and_then(<[u8]>::first_chunk).map_or(0, |bytes| {
            u64::from_le_bytes(*bytes) << ((start << 3) + 64 - self.at)
        });
        Word { word, used: 0 }
    }

    #[inline(always)]
    fn skip(&mut self, count: u64) {
        self.at -= count as i64;
    }

    fn read(&mut self, count: u8) -> usize {
        let value = self.peek().take(count);
        self.skip(count.into());
        value as usize
    }

    fn check_end(&self) -> Result<()> {
        if self.at == Self::START {
            Ok(())
        } else {
            Err(Failure::Malformed)
        }
    }

    /// Tells that the reader gave bits that the sequence does not have.
    #[inline(always)]
    fn is_past_start(&self) -> bool {
        self.at < Self::START
    }
}

/// The next bits of a sequence, from the highest bit.
struct Word {
    word: u64,
    used: u64,
}

impl Word {
    /// The next `count` bits, 32 or less.
    #[inline(always)]
    fn take(&mut self, count: u8) -> u64 {
        let count = u64::from(count);
        let value = self.word >> 1 >> (!count & 63);
        self.word <<= count;
        self.used += count;
        value
    }
}

#[derive(Clone, Copy, std::default::Default)]
struct State {
    symbol: Range,
    bits: u8,
    base: u16,
}

impl State {
    #[inline(always)]
    fn value(&self, word: &mut Word) -> usize {
        self.symbol.first as usize + word.take(self.symbol.bits) as usize
    }

    #[inline(always)]
    fn next(&self, word: &mut Word) -> usize {
        usize::from(self.base) + word.take(self.bits) as usize
    }
}

/// The table of a finite state entropy code.
struct Fse {
    states: Vec<State>,
    accuracy: u8,
}

impl Fse {
    fn single(symbol: Range) -> Self {
        let state = State {
            symbol,
            ..State::default()
        };
        Fse {
            states: vec![state],
            accuracy: 0,
        }
    }

    fn new(accuracy: u8, counts: &[i16], symbols: &[Range]) -> Result<Self> {
        let size = 1_usize << accuracy;
        let mut states = vec![State::default(); size];
        let mut free = size;
        for (symbol, _) in counts.iter().enumerate().filter(|(_, count)| **count == -1) {
            free = free.checked_sub(1).ok_or(Failure::Malformed)?;
            if let Some(state) = states.get_mut(free) {
                state.base = symbol as u16;
            }
        }
        let step = (size >> 1) + (size >> 3) + 3;
        let mut at = 0;
        for (symbol, &count) in counts.iter().enumerate() {
            for _ in 0..count {
                if let Some(state) = states.get_mut(at) {
                    state.base = symbol as u16;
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
            let symbol = usize::from(state.base);
            let next = next.get_mut(symbol).ok_or(Failure::Malformed)?;
            state.symbol = *symbols.get(symbol).ok_or(Failure::Malformed)?;
            let bits = accuracy - (next.ilog2() as u8).min(accuracy);
            state.bits = bits;
            state.base = ((*next << bits) - size as u32) as u16;
            *next += 1;
        }
        Ok(Fse { states, accuracy })
    }

    fn read(bytes: &mut Bytes<'_>, max_accuracy: u8, symbols: &[Range]) -> Result<Self> {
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
        let accuracy = bits(4, 4)? as u8 + 5;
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
            if counts.len() > symbols.len() {
                return Err(Failure::Malformed);
            }
        }
        if left != 0 {
            return Err(Failure::Malformed);
        }
        bytes.take(at.div_ceil(8))?;
        Fse::new(accuracy, &counts, symbols)
    }

    #[inline(always)]
    fn state(&self, at: usize) -> Result<&State> {
        self.states.get(at).ok_or(Failure::Malformed)
    }
}

const HUFFMAN_ENTRIES: usize = 1 << MAX_HUFFMAN_BITS;

struct Huffman {
    /// For each value of the next bits, the number of the bits in the code, and
    /// from bit 8 the symbol.
    entries: Box<[u16; HUFFMAN_ENTRIES]>,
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
            let table = Fse::read(&mut bytes, 6, &WEIGHTS)?;
            let mut bits = Bits::new(bytes.0)?;
            let mut states = [bits.read(table.accuracy), bits.read(table.accuracy)];
            if bits.is_past_start() {
                return Err(Failure::Malformed);
            }
            'weights: loop {
                for turn in [0, 1] {
                    if weights.len() == MAX_WEIGHTS {
                        return Err(Failure::Malformed);
                    }
                    let state = table.state(states[turn])?;
                    weights.push(state.symbol.first as u8);
                    states[turn] = usize::from(state.base) + bits.read(state.bits);
                    if bits.is_past_start() {
                        weights.push(table.state(states[1 - turn])?.symbol.first as u8);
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
        let mut entries = Vec::with_capacity(HUFFMAN_ENTRIES);
        for weight in 1..=max_bits as u8 {
            let bits = max_bits as u16 + 1 - u16::from(weight);
            let symbols = weights.iter().enumerate();
            for (symbol, _) in symbols.filter(|(_, found)| **found == weight) {
                let entry = (symbol as u16) << 8 | bits;
                entries.resize(entries.len() + (HUFFMAN_ENTRIES >> bits), entry);
            }
        }
        let entries = entries.try_into().map_err(|_| Failure::Malformed)?;
        Ok(Huffman { entries })
    }

    fn decode(&self, stream: &[u8], out: &mut [u8]) -> Result<()> {
        let mut bits = Bits::new(stream)?;
        let (words, rest) = out.as_chunks_mut::<5>();
        for word in words {
            self.decode_word(&mut bits, word);
        }
        self.decode_word(&mut bits, rest);
        bits.check_end()
    }

    /// Reads the symbols of `out`, five or less.
    #[inline(always)]
    fn decode_word(&self, bits: &mut Bits, out: &mut [u8]) {
        let mut word = bits.peek().word;
        let mut lens = 0;
        for symbol in out {
            let entry = self.entries[(word >> (u64::BITS - MAX_HUFFMAN_BITS)) as usize];
            *symbol = (entry >> 8) as u8;
            word <<= entry & 63;
            lens += u64::from(entry);
        }
        bits.skip(lens & 0xFF);
    }
}

struct Content {
    bytes: Vec<u8>,
    cap: usize,
    /// The length after the current frame, or `cap` when the frame does not tell
    /// its size.
    expected: usize,
    work: Work,
}

impl Content {
    fn len(&self) -> usize {
        self.bytes.len()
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

    /// The bytes with room for a block of `max_block` after them, but not after
    /// the end of the frame.
    fn with_room(&mut self, max_block: usize) -> Result<&mut [u8]> {
        let room = max_block.min(self.expected.saturating_sub(self.len()));
        self.reserve(room)?;
        self.bytes.resize(self.len() + room, 0);
        Ok(&mut self.bytes)
    }
}

struct Frame {
    /// The output before the frame, which its matches cannot use.
    start: usize,
    /// The largest distance of a match.
    window: usize,
    /// The largest content of a block.
    max_block: usize,
    huffman: Option<Huffman>,
    tables: [Option<Fse>; 3],
    offsets: [usize; 3],
    literals: Vec<u8>,
}

/// Decompresses the frames of `bytes`.
pub(crate) fn decompress(bytes: &[u8], cap: usize, work: &Work) -> Result<Vec<u8>> {
    let mut bytes = Bytes(bytes);
    let mut out = Content {
        bytes: Vec::new(),
        cap,
        expected: cap,
        work: work.clone(),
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
    let window = if is_single {
        None
    } else {
        Some(window_len(bytes.byte()?))
    };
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
    let window = window.or(size).unwrap_or(usize::MAX);
    let mut frame = Frame {
        start: out.len(),
        window,
        max_block: window.min(MAX_BLOCK),
        huffman: None,
        tables: [None, None, None],
        offsets: [1, 4, 8],
        literals: Vec::new(),
    };
    loop {
        out.work.spend(1, UNITS_PER_BLOCK)?;
        let head = bytes.number(3)? as usize;
        let len = head >> 3;
        if len > frame.max_block {
            return Err(Failure::Malformed);
        }
        match head >> 1 & 3 {
            0 => out.extend(bytes.take(len)?)?,
            1 => out.repeat(bytes.byte()?, len)?,
            2 => frame.block(Bytes(bytes.take(len)?), out)?,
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

/// The length of the window in the header of a frame (RFC 8878, section
/// 3.1.1.1.2).
fn window_len(descriptor: u8) -> usize {
    let base = 1_u64 << (10 + (descriptor >> 3));
    let len = base + base / 8 * u64::from(descriptor & 7);
    usize::try_from(len).unwrap_or(usize::MAX)
}

impl Frame {
    fn block(&mut self, mut bytes: Bytes<'_>, out: &mut Content) -> Result<()> {
        self.read_literals(&mut bytes, out)?;
        let count = match usize::from(bytes.byte()?) {
            few @ 0..128 => few,
            255 => bytes.number(2)? as usize + 0x7F00,
            high => (high - 128) << 8 | usize::from(bytes.byte()?),
        };
        if count == 0 {
            if !bytes.0.is_empty() {
                return Err(Failure::Malformed);
            }
            return self.end_block(0, &self.literals, out);
        }
        out.work.spend(1, UNITS_PER_TABLES)?;
        let modes = bytes.byte()?;
        if modes & 3 != 0 {
            return Err(Failure::Malformed);
        }
        let [lengths, offsets, matches] = &mut self.tables;
        let lengths = LITERAL_LENGTHS.table(modes >> 6, &mut bytes, lengths)?;
        let offsets = OFFSETS.table(modes >> 4 & 3, &mut bytes, offsets)?;
        let matches = MATCH_LENGTHS.table(modes >> 2 & 3, &mut bytes, matches)?;

        let mut bits = Bits::new(bytes.0)?;
        let mut length_at = bits.read(lengths.accuracy);
        let mut offset_at = bits.read(offsets.accuracy);
        let mut match_at = bits.read(matches.accuracy);
        let mut literals = Bytes(&self.literals);
        let mut last_offsets = self.offsets;
        let mut repeats = 0;
        let work = out.work.clone();
        let start = out.len();
        let mut at = start;
        let too_long = if out.expected == out.cap && out.cap - at < self.max_block {
            Failure::Limit
        } else {
            Failure::Malformed
        };
        let room = out.with_room(self.max_block)?;
        let [lengths, offsets, matches] =
            [lengths, offsets, matches].map(|table| &table.states[..]);
        for left in (0..count).rev() {
            let group = left % SEQUENCES + 1;
            if group == SEQUENCES || left + 1 == count {
                work.spend(group, UNITS_PER_SEQUENCE)?;
                work.spend(repeats, UNITS_PER_REPEAT)?;
                repeats = 0;
            }
            let length_state = lengths.get(length_at).ok_or(Failure::Malformed)?;
            let offset_state = offsets.get(offset_at).ok_or(Failure::Malformed)?;
            let match_state = matches.get(match_at).ok_or(Failure::Malformed)?;
            let mut word = bits.peek();
            let offset = offset_state.value(&mut word);
            let match_len = 3 + match_state.value(&mut word);
            bits.skip(word.used);
            let mut word = bits.peek();
            let literal_len = length_state.value(&mut word);
            if left > 0 {
                length_at = length_state.next(&mut word);
                match_at = match_state.next(&mut word);
                offset_at = offset_state.next(&mut word);
            }
            bits.skip(word.used);
            if bits.is_past_start() {
                return Err(Failure::Malformed);
            }
            let offset = next_offset(&mut last_offsets, offset, literal_len)?;
            let copied = literals.take(literal_len)?;
            match room.get_mut(at..at + literal_len + match_len) {
                Some(room) => room[..literal_len].copy_from_slice(copied),
                None => return Err(too_long),
            }
            at += literal_len;
            if offset > self.window.min(at - self.start) {
                return Err(Failure::Malformed);
            }
            repeats += copy_match(room, at, offset, match_len) - 1;
            at += match_len;
        }
        out.bytes.truncate(at);
        work.spend(repeats, UNITS_PER_REPEAT)?;
        self.offsets = last_offsets;
        bits.check_end()?;
        self.end_block(at - start, literals.0, out)
    }

    /// Writes the last literals of a block that has `len` bytes before them.
    fn end_block(&self, len: usize, literals: &[u8], out: &mut Content) -> Result<()> {
        if literals.len() > self.max_block - len {
            return Err(Failure::Malformed);
        }
        out.extend(literals)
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
        out.work.spend(len, UNITS_PER_LITERAL)?;
        if kind == 2 {
            out.work.spend(1, UNITS_PER_HUFFMAN_TABLE)?;
            self.huffman = Some(Huffman::read(&mut body)?);
        }
        let huffman = self.huffman.as_ref().ok_or(Failure::Malformed)?;
        self.literals.resize(len, 0);
        if form == 0 {
            return huffman.decode(body.0, &mut self.literals);
        }
        let mut streams = [0; 3];
        for stream in &mut streams {
            *stream = body.number(2)? as usize;
        }
        let part = len.div_ceil(4);
        if len < 3 * part {
            return Err(Failure::Malformed);
        }
        let mut parts = self.literals.chunks_mut(part.max(1));
        for stream in streams {
            let part = parts.next().unwrap_or_default();
            huffman.decode(body.take(stream)?, part)?;
        }
        huffman.decode(body.0, parts.next().unwrap_or_default())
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
            0 => Fse::new(self.default.accuracy, self.default.counts, self.symbols)?,
            1 => {
                let symbol = self.symbols.get(usize::from(bytes.byte()?));
                Fse::single(*symbol.ok_or(Failure::Malformed)?)
            }
            2 => Fse::read(bytes, self.max_accuracy, self.symbols)?,
            _ => return last.as_ref().ok_or(Failure::Malformed),
        };
        Ok(last.insert(table))
    }
}

/// The distance of a match. The values 0 to 2 name one of the last three
/// distances.
#[inline(always)]
fn next_offset(last: &mut [usize; 3], value: usize, literal_len: usize) -> Result<usize> {
    let [first, second, third] = *last;
    *last = match (value, literal_len) {
        (3.., _) => [value - 2, first, second],
        (0, 1..) => return Ok(first),
        (1, 1..) | (0, 0) => [second, first, third],
        (2, 1..) | (1, 0) => [third, first, second],
        (2, 0) => [first - 1, first, second],
    };
    if last[0] == 0 {
        return Err(Failure::Malformed);
    }
    Ok(last[0])
}
