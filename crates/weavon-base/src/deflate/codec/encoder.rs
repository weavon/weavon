use super::{DISTANCE, DISTANCE_BITS, Encoding, LENGTH, LENGTH_BITS, ORDER, Result, adler, fixed};
use crate::{BoundedBuf, Fuel, try_reserve_exact};
use alloc::vec::Vec;
use core::mem;

const WINDOW: usize = 32768;
const SLOTS: usize = 4096;
const MAX_TOKENS: usize = 16384;
const MAX_BLOCK: usize = u16::MAX as usize;

#[derive(Clone, Copy)]
enum Token {
    Literal(u8),
    Match { extra: u8, distance: u16 },
}

impl Token {
    fn len(self) -> usize {
        match self {
            Self::Literal(_) => 1,
            Self::Match { extra, .. } => extra as usize + 3,
        }
    }
}

struct Chains {
    head: [usize; SLOTS],
    back: Vec<u16>,
}

fn hash(bytes: &[u8]) -> usize {
    (bytes[0] as usize * 251 * 251 + bytes[1] as usize * 251 + bytes[2] as usize) % SLOTS
}

impl Chains {
    fn new(len: usize, fuel: &mut Fuel) -> Result<Self> {
        let mut back = Vec::new();
        let slots = len.min(WINDOW);
        try_reserve_exact(&mut back, slots, fuel)?;
        back.resize(slots, 0);
        Ok(Self {
            head: [usize::MAX; SLOTS],
            back,
        })
    }
    fn insert(&mut self, input: &[u8], i: usize) {
        if input.len() - i >= 3 {
            let old = mem::replace(&mut self.head[hash(&input[i..])], i);
            let gap = i.saturating_sub(old);
            self.back[i % WINDOW] = if gap <= WINDOW { gap as u16 } else { 0 };
        }
    }

    fn longest(&self, input: &[u8], i: usize, end: usize, fuel: &mut Fuel) -> Result<Token> {
        let mut best = Token::Literal(input[i]);
        let limit = (end - i).min(258);
        if limit < 3 {
            return Ok(best);
        }
        let mut pos = self.head[hash(&input[i..])];
        for _ in 0..128 {
            if pos >= i || i - pos > WINDOW {
                break;
            }
            fuel.step(1)?;
            if input[pos + best.len()] == input[i + best.len()] {
                let mut n = 0;
                while n < limit && input[pos + n] == input[i + n] {
                    n += 1;
                }
                let distance = i - pos;
                if n > best.len() && (n >= 4 || (n == 3 && distance <= 4096)) {
                    best = Token::Match {
                        extra: (n - 3) as u8,
                        distance: distance as u16,
                    };
                    if n == limit || n >= 128 {
                        break;
                    }
                }
            }
            let gap = self.back[pos % WINDOW] as usize;
            if gap == 0 {
                break;
            }
            pos -= gap;
        }
        Ok(best)
    }

    fn block(
        &mut self,
        data: &[u8],
        start: usize,
        tokens: &mut Vec<Token>,
        fuel: &mut Fuel,
    ) -> Result<usize> {
        tokens.clear();
        let end = start + (data.len() - start).min(MAX_BLOCK);
        let mut i = start;
        while i < end && tokens.len() < MAX_TOKENS {
            let mut token = self.longest(data, i, end, fuel)?;
            self.insert(data, i);
            if (3..16).contains(&token.len())
                && self.longest(data, i + 1, end, fuel)?.len() > token.len()
            {
                token = Token::Literal(data[i]);
            }
            for index in i + 1..i + token.len() {
                self.insert(data, index);
            }
            tokens.push(token);
            i += token.len();
        }
        Ok(i)
    }
}

fn package_merge<const N: usize>(
    freq: &[u32; N],
    depth: usize,
    fuel: &mut Fuel,
) -> Result<[u8; N]> {
    let mut result = [0; N];
    let mut leaves = [(0u32, 0usize); N];
    let mut n = 0;
    for (symbol, &weight) in freq.iter().enumerate() {
        if weight > 0 {
            leaves[n] = (weight, symbol);
            n += 1;
        }
    }
    if n <= 1 {
        result[leaves[0].1] = 1;
        return Ok(result);
    }
    fuel.step(n * (2 * depth + 9))?;
    let leaves = &mut leaves[..n];
    leaves.sort_unstable();
    const MAX_ENTRIES: usize = 2 * 286 - 2;
    let mut pairs = [[false; MAX_ENTRIES]; 15];
    let mut prev = [0u32; MAX_ENTRIES];
    let mut next = [0u32; MAX_ENTRIES];
    let mut count = 0;
    for row in &mut pairs[..depth] {
        let mut leaf = 0;
        let mut child = 0;
        let size = (n + count / 2).min(2 * n - 2);
        for k in 0..size {
            if child + 1 < count && (leaf == n || prev[child] + prev[child + 1] < leaves[leaf].0) {
                next[k] = prev[child] + prev[child + 1];
                row[k] = true;
                child += 2;
            } else {
                next[k] = leaves[leaf].0;
                leaf += 1;
            }
        }
        count = size;
        mem::swap(&mut prev, &mut next);
    }
    for row in pairs[..depth].iter().rev() {
        let packages = row[..count].iter().filter(|&&v| v).count();
        for &(_, symbol) in &leaves[..count - packages] {
            result[symbol] += 1;
        }
        count = packages * 2;
    }
    Ok(result)
}

#[derive(Clone, Copy, Default)]
struct Code {
    value: u16,
    width: u8,
}

fn canonical<const N: usize>(widths: &[u8; N]) -> [Code; N] {
    let mut next = [0u16; 16];
    for &width in widths {
        if width > 0 {
            next[width as usize] += 1;
        }
    }
    let mut base = 0;
    for slot in &mut next[1..] {
        let count = *slot;
        *slot = base;
        base = (base + count) << 1;
    }
    widths.map(|width| {
        let slot = &mut next[width as usize];
        let value = slot.reverse_bits() >> (16 - width.max(1));
        *slot += 1;
        Code { value, width }
    })
}

#[derive(Default, Clone, Copy)]
struct Run {
    symbol: u8,
    extra: u8,
    bits: u8,
}

struct Header {
    runs: [Run; 316],
    count: usize,
    literals: usize,
    offsets: usize,
    widths: [u8; 19],
    codes: usize,
}

fn used(widths: &[u8]) -> usize {
    widths.iter().rposition(|&v| v != 0).map_or(0, |i| i + 1)
}

impl Header {
    fn new(lit: &[u8], dist: &[u8], fuel: &mut Fuel) -> Result<Self> {
        let literals = used(lit);
        let offsets = used(dist);
        let mut all = [0u8; 316];
        let total = literals + offsets;
        all[..literals].copy_from_slice(&lit[..literals]);
        all[literals..total].copy_from_slice(&dist[..offsets]);
        let mut freq = [0; 19];
        let mut runs = [Run::default(); 316];
        let mut count = 0;
        let mut pos = 0;
        while pos < total {
            let value = all[pos];
            let n = all[pos..total]
                .iter()
                .take(138)
                .take_while(|&&v| v == value)
                .count();
            let (symbol, step, bits, base) = if value == 0 && n >= 11 {
                (18, n, 7, 11)
            } else if value == 0 && n >= 3 {
                (17, n, 3, 3)
            } else if n >= 3 && pos > 0 && all[pos - 1] == value {
                (16, n.min(6), 2, 3)
            } else {
                (value, 1, 0, 1)
            };
            runs[count] = Run {
                symbol,
                extra: (step - base) as u8,
                bits,
            };
            freq[symbol as usize] += 1;
            count += 1;
            pos += step;
        }
        let widths = package_merge(&freq, 7, fuel)?;
        let codes = used(&ORDER.map(|i| widths[i])).max(4);
        Ok(Self {
            runs,
            count,
            literals,
            offsets,
            widths,
            codes,
        })
    }

    fn bits(&self) -> usize {
        14 + self.codes * 3
            + self.runs[..self.count]
                .iter()
                .map(|r| (self.widths[r.symbol as usize] + r.bits) as usize)
                .sum::<usize>()
    }
}

fn indices(length: usize, distance: u16) -> (usize, usize) {
    (
        LENGTH.partition_point(|&n| n <= length) - 1,
        DISTANCE.partition_point(|&n| n <= distance as usize) - 1,
    )
}

struct Writer<'a> {
    out: &'a mut BoundedBuf,
    fuel: &'a mut Fuel,
    bits: u32,
    count: u8,
}

impl Writer<'_> {
    fn write(&mut self, bits: usize, count: u8) -> Result<()> {
        self.bits |= (bits as u32) << self.count;
        self.count += count;
        while self.count >= 8 {
            self.out.push(self.bits as u8, self.fuel)?;
            self.bits >>= 8;
            self.count -= 8;
        }
        Ok(())
    }
    fn align(&mut self) -> Result<()> {
        self.write(0, (8 - self.count) % 8)
    }
    fn code(&mut self, code: Code) -> Result<()> {
        self.write(code.value as usize, code.width)
    }
    fn stored(&mut self, data: &[u8], last: bool) -> Result<()> {
        self.write(last as usize, 3)?;
        self.align()?;
        self.write(data.len(), 16)?;
        self.write((!data.len()) & 0xffff, 16)?;
        self.out.extend_from_slice(data, self.fuel)?;
        Ok(())
    }
    fn header(&mut self, header: &Header) -> Result<()> {
        self.write(header.literals - 257, 5)?;
        self.write(header.offsets - 1, 5)?;
        self.write(header.codes - 4, 4)?;
        for &index in &ORDER[..header.codes] {
            self.write(header.widths[index] as usize, 3)?;
        }
        let codes = canonical(&header.widths);
        for run in &header.runs[..header.count] {
            self.code(codes[run.symbol as usize])?;
            self.write(run.extra as usize, run.bits)?;
        }
        Ok(())
    }

    fn tokens(&mut self, tokens: &[Token], lit: &[Code], dist: &[Code]) -> Result<()> {
        for &token in tokens {
            match token {
                Token::Literal(b) => self.code(lit[b as usize])?,
                Token::Match { distance, .. } => {
                    let length = token.len();
                    let (l, d) = indices(length, distance);
                    self.code(lit[257 + l])?;
                    self.write(length - LENGTH[l], LENGTH_BITS[l])?;
                    self.code(dist[d])?;
                    self.write(distance as usize - DISTANCE[d], DISTANCE_BITS[d])?;
                }
            }
        }
        self.code(lit[256])
    }

    fn block(&mut self, data: &[u8], tokens: &[Token], last: bool) -> Result<()> {
        self.fuel.step(316 + 19)?;
        let mut lit = [0u32; 286];
        let mut dist = [0u32; 30];
        lit[256] = 1;
        let mut extra = 0;
        for &token in tokens {
            match token {
                Token::Literal(b) => lit[b as usize] += 1,
                Token::Match { distance, .. } => {
                    let length = token.len();
                    let (l, d) = indices(length, distance);
                    lit[257 + l] += 1;
                    dist[d] += 1;
                    extra += (LENGTH_BITS[l] + DISTANCE_BITS[d]) as usize;
                }
            }
        }
        let dynamic_lit = package_merge(&lit, 15, self.fuel)?;
        let dynamic_dist = package_merge(&dist, 15, self.fuel)?;
        let header = Header::new(&dynamic_lit, &dynamic_dist, self.fuel)?;
        let cost = |l: &[u8], d: &[u8]| {
            lit.iter()
                .zip(l)
                .chain(dist.iter().zip(d))
                .map(|(&n, &width)| n as usize * width as usize)
                .sum::<usize>()
                + extra
        };
        let fixed_cost = cost(&fixed(), &[5; 32]);
        let dynamic_cost = cost(&dynamic_lit, &dynamic_dist) + header.bits();
        let stored_cost = 32 + 8 * data.len() + (8 - (self.count as usize + 3) % 8) % 8;
        if stored_cost <= fixed_cost.min(dynamic_cost) {
            self.stored(data, last)
        } else if fixed_cost <= dynamic_cost {
            self.write(2 + last as usize, 3)?;
            self.tokens(tokens, &canonical(&fixed()), &canonical(&[5; 32]))
        } else {
            self.write(4 + last as usize, 3)?;
            self.header(&header)?;
            self.tokens(tokens, &canonical(&dynamic_lit), &canonical(&dynamic_dist))
        }
    }

    fn compress(&mut self, data: &[u8]) -> Result<()> {
        if data.len() >= 3 {
            self.fuel.step(SLOTS)?;
        }
        if data.len() <= 3 {
            self.write(3, 3)?;
            let codes = canonical(&fixed());
            for &byte in data {
                self.code(codes[byte as usize])?;
            }
            return self.code(codes[256]);
        }
        let mut chains = Chains::new(data.len(), self.fuel)?;
        let mut tokens = Vec::new();
        try_reserve_exact(&mut tokens, data.len().min(MAX_TOKENS), self.fuel)?;
        let mut start = 0;
        while start < data.len() {
            let end = chains.block(data, start, &mut tokens, self.fuel)?;
            self.block(&data[start..end], &tokens, end == data.len())?;
            start = end;
        }
        Ok(())
    }
}

pub(super) fn encode(data: &[u8], mode: Encoding, zlib: bool, fuel: &mut Fuel) -> Result<Vec<u8>> {
    fuel.step(data.len().max(1))?;
    let mut out = BoundedBuf::new();
    if zlib {
        out.extend_from_slice(&[0x78, 0x01], fuel)?;
    }
    let mut writer = Writer {
        out: &mut out,
        fuel,
        bits: 0,
        count: 0,
    };
    match mode {
        Encoding::Fixed => writer.compress(data)?,
        Encoding::Stored => {
            let mut rest = data;
            loop {
                let (chunk, tail) = rest.split_at(rest.len().min(MAX_BLOCK));
                writer.stored(chunk, tail.is_empty())?;
                if tail.is_empty() {
                    break;
                }
                rest = tail;
            }
        }
    }
    writer.align()?;
    if zlib {
        out.extend_from_slice(&adler(data), fuel)?;
    }
    Ok(out.into_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skewed_frequencies_fill_the_tree_at_the_depth_limit() -> Result<()> {
        let mut freq = [1; 19];
        for i in 2..freq.len() {
            freq[i] = freq[i - 1] + freq[i - 2];
        }
        for depth in [7, 15] {
            let widths = package_merge(&freq, depth, &mut Fuel::new(0, 10000, 0))?;
            assert_eq!(widths.iter().max(), Some(&(depth as u8)));
            assert_eq!(
                widths
                    .iter()
                    .map(|&w| 1 << (depth - w as usize))
                    .sum::<usize>(),
                1 << depth
            );
        }
        Ok(())
    }

    #[test]
    fn repeat_alphabet_covers_all_three_runs() -> Result<()> {
        let mut lit = [0; 286];
        lit[..7].fill(3);
        lit[17] = 4;
        lit[256] = 4;
        let header = Header::new(&lit, &[1], &mut Fuel::new(0, 10000, 0))?;
        for (symbol, extra) in [(16, 3), (17, 7), (18, 127)] {
            assert!(
                header.runs[..header.count]
                    .iter()
                    .any(|r| (r.symbol, r.extra) == (symbol, extra))
            );
        }
        Ok(())
    }

    #[test]
    fn full_window_is_available_even_at_a_block_boundary() -> Result<()> {
        let mut data = [0u8; WINDOW + 258];
        for (i, b) in data[..258].iter_mut().enumerate() {
            *b = (i % 251 + 1) as u8;
        }
        data.copy_within(..258, WINDOW);
        let mut chains = Chains::new(data.len(), &mut Fuel::new(2 * WINDOW, 0, 0))?;
        for i in 0..WINDOW {
            chains.insert(&data, i);
        }
        let mut fuel = Fuel::new(0, 0, 0);
        assert_eq!(
            chains.longest(&data, WINDOW, data.len(), &mut fuel).err(),
            Some(super::super::DeflateError::Budget(
                crate::BudgetError::StepsExhausted
            ))
        );
        let token = chains.longest(&data, WINDOW, data.len(), &mut Fuel::new(0, 128, 0))?;
        assert!(matches!(
            token,
            Token::Match {
                extra: 255,
                distance: 32768
            }
        ));
        Ok(())
    }
}
