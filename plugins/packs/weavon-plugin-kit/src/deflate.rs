//! A decoder for deflate data (RFC 1951) that takes the measured fuel of each
//! code from a [`Work`]. Some codes use many times the fuel of the usual ones, so
//! the number of the bytes does not tell the fuel.

use weavon_plugin_sdk::Failure;

use crate::work::Work;

type Result<T> = std::result::Result<T, Failure>;

/// The measured fuel of a block with no data.
const UNITS_PER_BLOCK: u64 = 270;
/// The measured fuel to read the codes of a block and to make its tables.
const UNITS_PER_TABLES: u64 = 112_000;
const UNITS_PER_SECOND_ENTRY: u64 = 20;
/// The measured fuel of a step. A step reads two literals or fewer, and then a
/// literal, a match, or the end of the block.
const UNITS_PER_STEP: u64 = 95;
const UNITS_PER_LITERAL: u64 = 35;
const UNITS_PER_MATCH: u64 = 95;
/// The measured fuel to copy a part of a match. A match that is longer than its
/// distance has more than one part.
const UNITS_PER_PART: u64 = 47;
/// The measured fuel to read an entry of a second table.
const UNITS_PER_SECOND_TABLE: u64 = 40;
/// The measured fuel to read more bits of the data in the same step.
const UNITS_PER_REFILL: u64 = 35;
/// The decoder takes the fuel after this number of steps.
const STEPS: usize = 1 << 10;

const MAX_CODE_BITS: usize = 15;
const MAX_MATCH: usize = 258;
/// The longest output of a step.
const MAX_STEP: usize = 2 + MAX_MATCH;
const END_OF_BLOCK: usize = 256;

const LENGTH_BITS: [u8; 28] = [
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5,
];
const DISTANCE_BITS: [u8; 30] = [
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13,
    13,
];

/// The meaning of a code. The lowest six bits are its length. From bit 8 to
/// bit 12 there is the number of the extra bits. From bit 16 there is a literal,
/// the first length or distance, or the start of a second table. An entry with
/// no flag is wrong data.
type Entry = u32;
const LITERAL: Entry = 1 << 6;
/// The flag of a length or a distance.
const VALUE: Entry = 1 << 7;
const END: Entry = 1 << 13;
const SECOND_TABLE: Entry = 1 << 14;
const WRONG: Entry = 0;

/// The entries of values whose number of extra bits is in `bits`.
const fn ranges<const N: usize>(first: Entry, bits: [u8; N]) -> [Entry; N] {
    let mut entries = [0; N];
    let (mut at, mut value) = (0, first);
    while at < N {
        entries[at] = value << 16 | (bits[at] as Entry) << 8 | VALUE;
        value += 1 << bits[at];
        at += 1;
    }
    entries
}

fn literal_or_length(symbol: usize) -> Entry {
    const LENGTHS: [Entry; 28] = ranges(3, LENGTH_BITS);
    const LAST_LENGTH: usize = 285;
    match symbol {
        0..END_OF_BLOCK => (symbol as Entry) << 16 | LITERAL,
        END_OF_BLOCK => END,
        LAST_LENGTH => (MAX_MATCH as Entry) << 16 | VALUE,
        _ => LENGTHS.get(symbol - 257).copied().unwrap_or(WRONG),
    }
}

fn distance(symbol: usize) -> Entry {
    const DISTANCES: [Entry; 30] = ranges(1, DISTANCE_BITS);
    DISTANCES.get(symbol).copied().unwrap_or(WRONG)
}

/// The entries for the next `BITS` bits of the data, and then the second tables
/// for longer codes. Two or more symbols use a second table, so there are at
/// most 143 of them for literals and lengths, and 15 for distances.
struct Table<const BITS: usize, const LEN: usize>(Box<[Entry; LEN]>);

impl<const BITS: usize, const LEN: usize> Table<BITS, LEN> {
    const SECOND_LEN: usize = 1 << (MAX_CODE_BITS - BITS);

    /// Makes the table from the number of bits in the code of each symbol.
    fn new(lens: &[u8], entry: fn(usize) -> Entry, work: &Work) -> Result<Self> {
        let mut counts = [0_u32; MAX_CODE_BITS + 1];
        for &len in lens.iter().filter(|&&len| len > 0) {
            counts[usize::from(len)] += 1;
        }
        let mut next = [0_u32; MAX_CODE_BITS + 1];
        let (mut code, mut free, mut longest) = (0, 1_u32, 0);
        for (len, &count) in counts.iter().enumerate().skip(1) {
            code <<= 1;
            next[len] = code;
            code += count;
            free = (2 * free).checked_sub(count).ok_or(Failure::Malformed)?;
            if count > 0 {
                longest = len;
            }
        }
        // Only a code with no symbol, or with one symbol of one bit, can be
        // incomplete.
        if free > 0 && longest > 1 {
            return Err(Failure::Malformed);
        }
        let mut entries = vec![WRONG; LEN];
        let mut second_end = 1 << BITS;
        for (symbol, &len) in lens.iter().enumerate().filter(|(_, len)| **len > 0) {
            let bits = usize::from(len);
            let code = next[bits].reverse_bits() >> (u32::BITS - u32::from(len));
            next[bits] += 1;
            let entry = entry(symbol) | Entry::from(len);
            let code = code as usize;
            let (first, end, step) = if bits <= BITS {
                (code, 1 << BITS, 1 << bits)
            } else {
                let head = &mut entries[code & ((1 << BITS) - 1)];
                if *head == WRONG {
                    work.spend(Self::SECOND_LEN, UNITS_PER_SECOND_ENTRY)?;
                    *head = (second_end as Entry) << 16 | SECOND_TABLE;
                    second_end += Self::SECOND_LEN;
                }
                let start = (*head >> 16) as usize;
                let end = start + Self::SECOND_LEN;
                (start + (code >> BITS), end, 1 << (bits - BITS))
            };
            let mut at = first;
            while at < end {
                entries[at] = entry;
                at += step;
            }
        }
        let entries = entries.into_boxed_slice().try_into();
        Ok(Table(entries.map_err(|_| Failure::Malformed)?))
    }

    #[inline(always)]
    fn first(&self, word: u64) -> Entry {
        self.0[word as usize & ((1 << BITS) - 1)]
    }

    /// The entry of a code that is longer than `BITS`.
    #[inline(always)]
    fn second(&self, first: Entry, word: u64) -> Entry {
        let at = (word >> BITS) as usize & (Self::SECOND_LEN - 1);
        self.0[((first >> 16) as usize + at) & (LEN - 1)]
    }
}

type Literals = Table<10, 8192>;
type Distances = Table<8, 4096>;

struct Codes {
    literals: Literals,
    distances: Distances,
}

impl Codes {
    fn fixed(work: &Work) -> Result<Codes> {
        let lens = |at| match at {
            0..144 => 8,
            144..256 => 9,
            256..280 => 7,
            _ => 8,
        };
        Ok(Codes {
            literals: Table::new(
                &std::array::from_fn::<_, 288, _>(lens),
                literal_or_length,
                work,
            )?,
            distances: Table::new(&[5; 32], distance, work)?,
        })
    }
}

struct Bits<'a> {
    bytes: &'a [u8],
    /// The number of the bits that the decoder read.
    at: usize,
}

impl Bits<'_> {
    /// The next 57 or more bits, from the lowest bit. After the end of the data
    /// the bits are zero.
    #[inline(always)]
    fn peek(&self) -> u64 {
        let start = self.at >> 3;
        let word = match self
            .bytes
            .get(start..start + 8)
            .and_then(<[u8]>::first_chunk)
        {
            Some(bytes) => u64::from_le_bytes(*bytes),
            None => last_word(self.bytes, start),
        };
        word >> (self.at & 7)
    }

    fn read(&mut self, count: usize) -> usize {
        let value = self.peek() as usize & ((1 << count) - 1);
        self.at += count;
        value
    }

    fn check_end(&self) -> Result<()> {
        if self.at <= 8 * self.bytes.len() {
            Ok(())
        } else {
            Err(Failure::Malformed)
        }
    }
}

#[cold]
#[inline(never)]
fn last_word(bytes: &[u8], start: usize) -> u64 {
    let bytes = bytes.iter().skip(start).rev();
    bytes.fold(0, |word, byte| word << 8 | u64::from(*byte))
}

/// The output of a decoder.
struct Room<'o> {
    bytes: &'o mut Vec<u8>,
    /// The start of the content, which the matches can use.
    start: usize,
    at: usize,
    cap: usize,
    /// The failure of content that is longer than the cap.
    too_long: Failure,
}

impl Room<'_> {
    /// The last position where a step has room. At the cap, each write has a
    /// check.
    fn last_start(&self) -> usize {
        let len = self.bytes.len();
        if len == self.cap {
            len
        } else {
            len.saturating_sub(MAX_STEP)
        }
    }

    /// Makes room for `len` more bytes, or for the bytes to the cap.
    fn grow(&mut self, len: usize) -> Result<()> {
        const SMALLEST: usize = 64 << 10;
        let old = self.bytes.len();
        if len <= old - self.at || old == self.cap {
            return Ok(());
        }
        let len = len.max(self.at).max(SMALLEST).min(self.cap - self.at);
        let more = self.at + len - old;
        self.bytes
            .try_reserve_exact(more)
            .map_err(|_| Failure::Limit)?;
        self.bytes.resize(old + more, 0);
        Ok(())
    }
}

/// Copies `len` bytes to `at` from `distance`, which is 1 or more. The copy can read
/// bytes that it wrote. The result is the number of parts of the copy.
///
/// # Panics
///
/// When `bytes` does not have the bytes from `at - distance` to `at + len`.
#[inline(always)]
pub fn copy_match(bytes: &mut [u8], at: usize, distance: usize, len: usize) -> usize {
    let mut parts = 0;
    let mut copied = 0;
    while copied < len {
        let count = (len - copied).min(distance + copied);
        bytes.copy_within(at - distance..at - distance + count, at + copied);
        copied += count;
        parts += 1;
    }
    parts
}

/// Decompresses the deflate data at the start of `data`, and puts the content
/// after `out`. The result is the number of bytes that the data has.
///
/// # Errors
///
/// [`Failure::Malformed`] for data that breaks its format or ends too early,
/// [`Failure::Limit`] when the budget is too small, and `too_long` when `out`
/// becomes longer than `cap`.
pub fn decompress(
    data: &[u8],
    out: &mut Vec<u8>,
    cap: usize,
    too_long: Failure,
    work: &Work,
) -> Result<usize> {
    let start = out.len();
    let mut room = Room {
        bytes: out,
        start,
        at: start,
        cap: cap.max(start),
        too_long,
    };
    let mut bits = Bits { bytes: data, at: 0 };
    let mut fixed = None;
    loop {
        work.spend(1, UNITS_PER_BLOCK)?;
        let is_last = bits.read(1) == 1;
        match bits.read(2) {
            0 => stored(&mut bits, &mut room)?,
            1 => {
                let codes = match &mut fixed {
                    Some(codes) => codes,
                    None => {
                        work.spend(1, UNITS_PER_TABLES)?;
                        fixed.insert(Codes::fixed(work)?)
                    }
                };
                block(&mut bits, codes, &mut room, work)?;
            }
            2 => {
                work.spend(1, UNITS_PER_TABLES)?;
                let codes = own_codes(&mut bits, work)?;
                block(&mut bits, &codes, &mut room, work)?;
            }
            _ => return Err(Failure::Malformed),
        }
        bits.check_end()?;
        if is_last {
            let len = room.at;
            out.truncate(len);
            return Ok(bits.at.div_ceil(8));
        }
    }
}

fn stored(bits: &mut Bits<'_>, room: &mut Room<'_>) -> Result<()> {
    bits.at = bits.at.next_multiple_of(8);
    let (len, check) = (bits.read(16), bits.read(16));
    let start = bits.at / 8;
    let bytes = bits
        .bytes
        .get(start..start + len)
        .ok_or(Failure::Malformed)?;
    if len != !check & 0xFFFF {
        return Err(Failure::Malformed);
    }
    bits.at += 8 * len;
    room.grow(len)?;
    let end = room.at + len;
    let part = room.bytes.get_mut(room.at..end).ok_or(room.too_long)?;
    part.copy_from_slice(bytes);
    room.at = end;
    Ok(())
}

fn own_codes(bits: &mut Bits<'_>, work: &Work) -> Result<Codes> {
    const ORDER: [usize; 19] = [
        16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
    ];
    const MAX_LITERALS: usize = 286;
    const MAX_DISTANCES: usize = 30;
    let literals = 257 + bits.read(5);
    let distances = 1 + bits.read(5);
    let count = 4 + bits.read(4);
    if literals > MAX_LITERALS || distances > MAX_DISTANCES {
        return Err(Failure::Malformed);
    }
    let mut lens = [0; 19];
    for at in ORDER.into_iter().take(count) {
        lens[at] = bits.read(3) as u8;
    }
    let table = Table::<7, 512>::new(&lens, |symbol| (symbol as Entry) << 16 | VALUE, work)?;
    let mut lens = [0; MAX_LITERALS + MAX_DISTANCES];
    let mut at = 0;
    while at < literals + distances {
        let entry = table.first(bits.peek());
        if entry & VALUE == 0 {
            return Err(Failure::Malformed);
        }
        bits.at += (entry & 63) as usize;
        let last = |lens: &[u8]| at.checked_sub(1).map(|at| lens[at]);
        let (len, count) = match entry >> 16 {
            16 => (last(&lens).ok_or(Failure::Malformed)?, 3 + bits.read(2)),
            17 => (0, 3 + bits.read(3)),
            18 => (0, 11 + bits.read(7)),
            len => (len as u8, 1),
        };
        let end = at + count;
        if end > literals + distances {
            return Err(Failure::Malformed);
        }
        lens[at..end].fill(len);
        at = end;
    }
    let (literal_lens, distance_lens) = lens[..at].split_at(literals);
    if literal_lens[END_OF_BLOCK] == 0 {
        return Err(Failure::Malformed);
    }
    Ok(Codes {
        literals: Table::new(literal_lens, literal_or_length, work)?,
        distances: Table::new(distance_lens, distance, work)?,
    })
}

/// Reads the codes of a block to its end.
fn block(bits: &mut Bits<'_>, codes: &Codes, room: &mut Room<'_>, work: &Work) -> Result<()> {
    loop {
        // The steps and the output are small, so the decoder can take their fuel
        // after them.
        room.grow(MAX_STEP)?;
        let done = steps(bits, codes, room)?;
        let literals = room.at - done.start - done.copied;
        work.spend(done.steps, UNITS_PER_STEP)?;
        work.spend(literals, UNITS_PER_LITERAL)?;
        work.spend(done.matches, UNITS_PER_MATCH)?;
        work.spend(done.parts, UNITS_PER_PART)?;
        work.spend(done.second_tables, UNITS_PER_SECOND_TABLE)?;
        work.spend(done.refills, UNITS_PER_REFILL)?;
        if done.is_end {
            return Ok(());
        }
        bits.check_end()?;
    }
}

/// The work of [`steps`].
struct Done {
    start: usize,
    steps: usize,
    matches: usize,
    parts: usize,
    second_tables: usize,
    refills: usize,
    /// The number of bytes that matches wrote.
    copied: usize,
    is_end: bool,
}

fn steps(bits: &mut Bits<'_>, codes: &Codes, room: &mut Room<'_>) -> Result<Done> {
    // Two literals, a length, and its extra bits have 40 bits or less, and
    // a distance with its extra bits has 28.
    const MAX_USED: u32 = 57 - 28;
    let mut done = Done {
        start: room.at,
        steps: 0,
        matches: 0,
        parts: 0,
        second_tables: 0,
        refills: 0,
        copied: 0,
        is_end: false,
    };
    let last = room.last_start();
    let too_long = room.too_long;
    let out = room.bytes.as_mut_slice();
    let mut at = room.at;
    while at <= last && done.steps < STEPS {
        done.steps += 1;
        let mut word = bits.peek();
        let mut used = 0;
        let mut entry = codes.literals.first(word);
        for _ in 0..2 {
            if entry & LITERAL == 0 {
                break;
            }
            *out.get_mut(at).ok_or(too_long)? = (entry >> 16) as u8;
            at += 1;
            used += entry & 63;
            word >>= entry & 63;
            entry = codes.literals.first(word);
        }
        if entry & (LITERAL | VALUE) == 0 {
            if entry & SECOND_TABLE != 0 {
                entry = codes.literals.second(entry, word);
                done.second_tables += 1;
            }
            if entry & END != 0 {
                bits.at += (used + (entry & 63)) as usize;
                done.is_end = true;
                break;
            }
            if entry & (LITERAL | VALUE) == 0 {
                return Err(Failure::Malformed);
            }
        }
        if entry & LITERAL != 0 {
            *out.get_mut(at).ok_or(too_long)? = (entry >> 16) as u8;
            at += 1;
            bits.at += (used + (entry & 63)) as usize;
            continue;
        }
        let len = value(entry, &mut word, &mut used);
        if used > MAX_USED {
            bits.at += used as usize;
            used = 0;
            word = bits.peek();
            done.refills += 1;
        }
        let mut entry = codes.distances.first(word);
        if entry & VALUE == 0 {
            if entry & SECOND_TABLE != 0 {
                entry = codes.distances.second(entry, word);
                done.second_tables += 1;
            }
            if entry & VALUE == 0 {
                return Err(Failure::Malformed);
            }
        }
        let distance = value(entry, &mut word, &mut used);
        bits.at += used as usize;
        if distance > at - room.start {
            return Err(Failure::Malformed);
        }
        if len > out.len() - at {
            return Err(too_long);
        }
        done.matches += 1;
        done.copied += len;
        done.parts += copy_match(out, at, distance, len);
        at += len;
    }
    room.at = at;
    Ok(done)
}

/// Reads a length or a distance. The bits of its code are the lowest bits of
/// `word`.
#[inline(always)]
fn value(entry: Entry, word: &mut u64, used: &mut u32) -> usize {
    let (code_bits, extra_bits) = (entry & 63, entry >> 8 & 31);
    let extra = (*word >> code_bits) as u32 & ((1 << extra_bits) - 1);
    *word >>= code_bits + extra_bits;
    *used += code_bits + extra_bits;
    ((entry >> 16) + extra) as usize
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use flate2::Compression;
    use flate2::write::DeflateEncoder;

    use super::*;

    const CAP: usize = 1 << 20;

    fn content(data: &[u8], cap: usize) -> Result<Vec<u8>> {
        let mut out = Vec::new();
        let taken = decompress(data, &mut out, cap, Failure::Limit, &Work::default())?;
        assert_eq!(taken, data.len());
        Ok(out)
    }

    fn encode(content: &[u8], level: u32) -> Vec<u8> {
        let mut encoder = DeflateEncoder::new(Vec::new(), Compression::new(level));
        encoder.write_all(content).unwrap();
        encoder.finish().unwrap()
    }

    const X: &str = "10101000";
    const SHORTEST_MATCH: &str = "0000001";
    const DISTANCE_1: &str = "00000";
    const DISTANCE_2: &str = "00001";

    /// A last block that has `codes`, which are fixed codes.
    fn fixed_block(codes: &[&str]) -> Vec<u8> {
        let bits = ["110", &codes.concat(), "0000000"].concat();
        let byte = |bits: &[u8]| bits.iter().rev().fold(0, |byte, bit| byte << 1 | bit & 1);
        bits.as_bytes().chunks(8).map(byte).collect()
    }

    /// A text with common and rare bytes, so some codes are long.
    fn mixed_text() -> Vec<u8> {
        let numbers = (0..40_000_u32).map(|at| at.wrapping_mul(0x9E37_79B9) >> 8);
        numbers
            .map(|number| (number % 256).leading_zeros() as u8 ^ (number % 251 / 200) as u8)
            .chain(0..=255)
            .chain(vec![b'a'; 1_000])
            .collect()
    }

    #[test]
    fn data_of_each_type_of_block_gives_its_content() {
        for text in [b"".as_slice(), b"text", &mixed_text()] {
            for level in 0..=9 {
                let data = encode(text, level);
                assert!(content(&data, CAP) == Ok(text.to_vec()), "level {level}");
            }
        }
    }

    #[test]
    fn the_content_can_be_as_long_as_the_cap() {
        let text = mixed_text();
        for level in [0, 1, 9] {
            let data = encode(&text, level);
            assert!(content(&data, text.len()) == Ok(text.clone()));
            assert_eq!(content(&data, text.len() - 1), Err(Failure::Limit));
        }
    }

    #[test]
    fn data_that_ends_too_early_is_malformed() {
        let data = encode(&mixed_text(), 9);
        for len in (0..data.len()).step_by(97).chain([data.len() - 1]) {
            assert_eq!(content(&data[..len], CAP), Err(Failure::Malformed), "{len}");
        }
    }

    #[test]
    fn a_match_cannot_use_the_bytes_before_the_content() {
        let inflate = |distance: &str| {
            let data = fixed_block(&[X, SHORTEST_MATCH, distance]);
            let mut out = b"before".to_vec();
            decompress(&data, &mut out, CAP, Failure::Limit, &Work::default())?;
            Ok(out)
        };
        assert_eq!(inflate(DISTANCE_1), Ok(b"beforexxxx".to_vec()));
        assert_eq!(inflate(DISTANCE_2), Err(Failure::Malformed));
    }

    #[cfg(feature = "testing")]
    #[test]
    fn codes_of_fifteen_bits_give_the_content_of_a_different_decoder() {
        use std::io::Read;

        for has_literals in [false, true] {
            let (data, expected) = crate::testing::long_codes(1_000, has_literals);
            let mut other = Vec::new();
            let mut decoder = flate2::read::DeflateDecoder::new(data.as_slice());
            decoder.read_to_end(&mut other).unwrap();
            assert!(other == expected);
            assert!(content(&data, CAP) == Ok(expected));
        }
    }

    #[test]
    fn a_reserved_type_of_block_is_malformed() {
        assert_eq!(content(&[7, 0, 0, 0, 0], CAP), Err(Failure::Malformed));
    }

    #[test]
    fn blocks_with_no_data_use_the_budget() {
        let data = [0, 0, 0, 0xFF, 0xFF].repeat(100_000);
        assert_eq!(content(&data, CAP), Err(Failure::Limit));
    }

    #[test]
    fn the_shortest_matches_use_the_budget() {
        let matches = |count: usize| {
            let matches = [SHORTEST_MATCH, DISTANCE_1].repeat(count);
            fixed_block(&[X, &matches.concat()])
        };
        assert!(content(&matches(1_000), CAP) == Ok(vec![b'x'; 3_001]));
        assert_eq!(content(&matches(340_000), CAP), Err(Failure::Limit));
    }
}
