use crate::{BrotliError::Huffman, Result, bits::Input};
use weavon_base::{BoundedVec, Fuel};

const MAX_ALPHABET: usize = 16 + 120 + (124 << 3);
const SYMBOL_BITS: u16 = 11;

pub(super) enum Tree {
    Single(usize),
    Code {
        counts: [u16; 16],
        symbols: BoundedVec<u16>,
        fast: BoundedVec<u16>,
    },
}

impl Tree {
    pub fn read(input: &mut Input<'_>, alphabet: usize) -> Result<Self> {
        input.fuel.step(alphabet)?;
        let mut lengths = [0; MAX_ALPHABET];
        let lengths = &mut lengths[..alphabet];
        let skip = input.read(2)?;
        if skip == 1 {
            let count = 1 + input.read(2)?;
            let width = (alphabet - 1).ilog2() as u8 + 1;
            let mut ids = [0; 4];
            for i in 0..count {
                let id = input.read(width)?;
                if id >= alphabet || ids[..i].contains(&id) {
                    return Err(Huffman);
                }
                ids[i] = id;
            }
            let sizes = match count {
                1 => return Ok(Self::Single(ids[0])),
                2 => [1, 1, 0, 0],
                3 => [1, 2, 2, 0],
                _ if input.read(1)? == 0 => [2; 4],
                _ => [1, 2, 3, 3],
            };
            for i in 0..count {
                lengths[ids[i]] = sizes[i];
            }
        } else {
            read_lengths(input, skip, lengths)?;
        }
        Self::canonical(lengths, input.fuel)
    }

    fn canonical(lengths: &[u8], fuel: &mut Fuel) -> Result<Self> {
        let mut counts = [0u16; 16];
        for &len in lengths {
            counts[len as usize] += 1;
        }
        let used = lengths.len() - usize::from(counts[0]);
        if used == 1 {
            return Ok(Self::Single(
                lengths.iter().position(|&n| n != 0).ok_or(Huffman)?,
            ));
        }
        let mut free = 1usize;
        let mut offsets = [0; 16];
        let mut next = 0;
        for bits in 1..=15 {
            let n = usize::from(counts[bits]);
            free = (free * 2).checked_sub(n).ok_or(Huffman)?;
            offsets[bits] = next;
            next += n;
        }
        if free != 0 {
            return Err(Huffman);
        }
        let mut symbols = BoundedVec::new();
        symbols.try_reserve_exact(used, fuel)?;
        for _ in 0..used {
            symbols.push(0, fuel)?;
        }
        for (id, &len) in lengths.iter().enumerate() {
            if len != 0 {
                let offset = &mut offsets[len as usize];
                symbols[*offset] = id as u16;
                *offset += 1;
            }
        }
        let mut fast = BoundedVec::new();
        if used > 16 {
            fuel.step(256)?;
            fast.extend_from_slice(&[0; 256], fuel)?;
            let mut code = 0u16;
            let mut ids = symbols.iter();
            for (bits, &n) in counts.iter().enumerate().take(9).skip(1) {
                code <<= 1;
                for &id in ids.by_ref().take(n as usize) {
                    let first = usize::from(code.reverse_bits() >> (16 - bits));
                    for slot in fast[first..].iter_mut().step_by(1 << bits) {
                        *slot = ((bits as u16) << SYMBOL_BITS) | id;
                    }
                    code += 1;
                }
            }
        }
        Ok(Self::Code {
            counts,
            symbols,
            fast,
        })
    }

    pub fn max_symbol(&self) -> usize {
        match self {
            Self::Single(id) => *id,
            Self::Code { symbols, .. } => symbols.iter().copied().max().map_or(0, usize::from),
        }
    }

    #[inline]
    pub fn symbol(&self, input: &mut Input<'_>) -> Result<usize> {
        input.fuel.step(1)?;
        let (counts, symbols, fast) = match self {
            Self::Single(id) => return Ok(*id),
            Self::Code {
                counts,
                symbols,
                fast,
            } => (counts, symbols, fast),
        };
        if !fast.is_empty() {
            let entry = fast[input.peek_byte()];
            if entry != 0 {
                input.read((entry >> SYMBOL_BITS) as u8)?;
                return Ok(usize::from(entry & ((1 << SYMBOL_BITS) - 1)));
            }
        }
        let mut offset = 0;
        let mut code = 0;
        for &count in &counts[1..] {
            code = code * 2 + input.read(1)?;
            let n = usize::from(count);
            if code < n {
                return Ok(usize::from(symbols[offset + code]));
            }
            code -= n;
            offset += n;
        }
        Err(Huffman)
    }
}

fn read_lengths(input: &mut Input<'_>, skip: usize, lengths: &mut [u8]) -> Result<()> {
    const ORDER: [usize; 18] = [1, 2, 3, 4, 0, 5, 17, 6, 16, 7, 8, 9, 10, 11, 12, 13, 14, 15];
    input.fuel.step(18)?;
    let mut sizes = [0; 18];
    let mut space = 32usize;
    for &id in &ORDER[skip..] {
        let len = match input.read(2)? {
            0 => 0,
            1 => 4,
            2 => 3,
            _ if input.read(1)? == 0 => 2,
            _ if input.read(1)? == 0 => 1,
            _ => 5,
        };
        sizes[id] = len;
        if len != 0 {
            space = space.checked_sub(32 >> len).ok_or(Huffman)?;
            if space == 0 {
                break;
            }
        }
    }
    let tree = Tree::canonical(&sizes, input.fuel)?;
    let mut pos = 0;
    let mut previous = 8;
    let mut last_code = 0;
    let mut repeat = 0usize;
    let mut space = 32768usize;
    while space != 0 {
        if pos == lengths.len() {
            return Err(Huffman);
        }
        let code = tree.symbol(input)?;
        let (len, count) = if code < 16 {
            if code != 0 {
                previous = code as u8;
            }
            (code as u8, 1)
        } else {
            let (len, width) = if code == 16 { (previous, 2) } else { (0, 3) };
            let old = if last_code == code { repeat } else { 0 };
            repeat = (old.saturating_sub(2) << width) + 3 + input.read(width)?;
            (len, repeat - old)
        };
        last_code = code;
        let end = pos + count;
        let run = lengths.get_mut(pos..end).ok_or(Huffman)?;
        if len != 0 {
            space = space.checked_sub(count * (32768 >> len)).ok_or(Huffman)?;
            run.fill(len);
        }
        pos = end;
    }
    Ok(())
}
