use crate::{
    BrotliError::*,
    Result,
    bits::Input,
    context::{self, Map},
    dictionary,
    output::Output,
    prefix::Tree,
};
use weavon_base::BoundedVec;

const BLOCK: [(usize, u8); 26] = [
    (1, 2),
    (5, 2),
    (9, 2),
    (13, 2),
    (17, 3),
    (25, 3),
    (33, 3),
    (41, 3),
    (49, 4),
    (65, 4),
    (81, 4),
    (97, 4),
    (113, 5),
    (145, 5),
    (177, 5),
    (209, 5),
    (241, 6),
    (305, 6),
    (369, 7),
    (497, 8),
    (753, 9),
    (1265, 10),
    (2289, 11),
    (4337, 12),
    (8433, 13),
    (16625, 24),
];

const INSERT: [(usize, u8); 24] = [
    (0, 0),
    (1, 0),
    (2, 0),
    (3, 0),
    (4, 0),
    (5, 0),
    (6, 1),
    (8, 1),
    (10, 2),
    (14, 2),
    (18, 3),
    (26, 3),
    (34, 4),
    (50, 4),
    (66, 5),
    (98, 5),
    (130, 6),
    (194, 7),
    (322, 8),
    (578, 9),
    (1090, 10),
    (2114, 12),
    (6210, 14),
    (22594, 24),
];

const COPY: [(usize, u8); 24] = [
    (2, 0),
    (3, 0),
    (4, 0),
    (5, 0),
    (6, 0),
    (7, 0),
    (8, 0),
    (9, 0),
    (10, 1),
    (12, 1),
    (14, 2),
    (18, 2),
    (22, 3),
    (30, 3),
    (38, 4),
    (54, 4),
    (70, 5),
    (102, 5),
    (134, 6),
    (198, 7),
    (326, 8),
    (582, 9),
    (1094, 10),
    (2118, 24),
];

const GROUP: [(usize, usize); 11] = [
    (0, 0),
    (0, 8),
    (0, 0),
    (0, 8),
    (8, 0),
    (8, 8),
    (0, 16),
    (16, 0),
    (8, 16),
    (16, 8),
    (16, 16),
];

fn length(input: &mut Input<'_>, (base, bits): (usize, u8)) -> Result<usize> {
    Ok(base + input.read(bits)?)
}

struct Blocks {
    count: usize,
    switch: Option<Switch>,
}

struct Switch {
    types: Tree,
    lengths: Tree,
    previous: usize,
    current: usize,
    remaining: usize,
    seen: [bool; 256],
}

impl Blocks {
    fn read(input: &mut Input<'_>) -> Result<Self> {
        let count = input.count()?;
        let switch = if count == 1 {
            None
        } else {
            let types = Tree::read(input, count + 2)?;
            let lengths = Tree::read(input, BLOCK.len())?;
            let id = lengths.symbol(input)?;
            let remaining = length(input, BLOCK[id])?;
            let mut seen = [false; 256];
            seen[0] = true;
            Some(Switch {
                types,
                lengths,
                previous: 1,
                current: 0,
                remaining,
                seen,
            })
        };
        Ok(Self { count, switch })
    }

    fn next(&mut self, input: &mut Input<'_>) -> Result<usize> {
        let Some(s) = &mut self.switch else {
            return Ok(0);
        };
        if s.remaining == 0 {
            let next = match s.types.symbol(input)? {
                0 => s.previous,
                1 => (s.current + 1) % self.count,
                id => id - 2,
            };
            s.previous = s.current;
            s.current = next;
            s.seen[next] = true;
            let id = s.lengths.symbol(input)?;
            s.remaining = length(input, BLOCK[id])?;
        }
        s.remaining -= 1;
        Ok(s.current)
    }

    fn finish(&self) -> Result<()> {
        if let Some(s) = &self.switch
            && s.seen[..self.count].contains(&false)
        {
            return Err(BlockType);
        }
        Ok(())
    }
}

fn trees(input: &mut Input<'_>, count: usize, alphabet: usize) -> Result<BoundedVec<Tree>> {
    input.fuel.step(count)?;
    let mut list = BoundedVec::new();
    list.try_reserve_exact(count, input.fuel)?;
    for _ in 0..count {
        list.push(Tree::read(input, alphabet)?, input.fuel)?;
    }
    Ok(list)
}

fn validate_large_distance(code: usize, direct: usize, postfix: usize) -> Result<()> {
    if code < 16 + direct {
        return Ok(());
    }
    let n = code - 16 - direct;
    let high = n >> postfix;
    let low = n & ((1 << postfix) - 1);
    let bits = 1 + (high >> 1);
    let max_offset = ((3 + (high & 1) as u128) << bits) - 5;
    let max_distance = (max_offset << postfix) + (low + direct + 1) as u128;
    if max_distance > (1u128 << 63) - 4 {
        return Err(Distance);
    }
    Ok(())
}

fn distance(
    input: &mut Input<'_>,
    code: usize,
    recent: &[usize; 4],
    direct: usize,
    postfix: usize,
) -> Result<usize> {
    match code {
        0..=3 => Ok(recent[code]),
        4..=15 => {
            let last = recent[(code - 4) / 6];
            let delta = 1 + ((code - 4) % 6) / 2;
            if code & 1 == 0 {
                last.checked_sub(delta).filter(|&d| d != 0).ok_or(Distance)
            } else {
                last.checked_add(delta).ok_or(Distance)
            }
        }
        _ if code < 16 + direct => Ok(code - 15),
        _ => {
            let n = code - 16 - direct;
            let high = n >> postfix;
            let low = n & ((1 << postfix) - 1);
            let bits = 1 + (high >> 1);
            let offset = ((2 + (high & 1) as u64) << bits) - 4;
            let value = ((offset + input.distance_extra(bits as u8)?) << postfix)
                + (low + direct + 1) as u64;
            usize::try_from(value).map_err(|_| Distance)
        }
    }
}

pub(super) fn compressed(
    input: &mut Input<'_>,
    out: &mut Output<'_>,
    recent: &mut [usize; 4],
    len: usize,
) -> Result<()> {
    let mut literals = Blocks::read(input)?;
    let mut commands = Blocks::read(input)?;
    let mut distances = Blocks::read(input)?;
    let postfix = input.read(2)?;
    let direct = input.read(4)? << postfix;
    let mut modes = [0; 256];
    input.fuel.step(literals.count)?;
    for mode in &mut modes[..literals.count] {
        *mode = input.read(2)? as u8;
    }
    let literal_map = Map::read(input, 64 * literals.count)?;
    let distance_map = Map::read(input, 4 * distances.count)?;
    let literal_trees = trees(input, literal_map.trees, 256)?;
    let command_trees = trees(input, commands.count, 704)?;
    let groups = if out.window.large { 124 } else { 48 };
    let distance_trees = trees(input, distance_map.trees, 16 + direct + (groups << postfix))?;
    if out.window.large {
        for tree in &distance_trees[..] {
            validate_large_distance(tree.max_symbol(), direct, postfix)?;
        }
    }

    out.prepare(len, input.fuel)?;
    let mut remaining = len;
    while remaining != 0 {
        let command = command_trees[commands.next(input)?].symbol(input)?;
        let (ins, copy) = GROUP[command >> 6];
        let insert = length(input, INSERT[ins + ((command >> 3) & 7)])?;
        let copy = length(input, COPY[copy + (command & 7)])?;
        remaining = remaining.checked_sub(insert).ok_or(BlockLength)?;
        for _ in 0..insert {
            let block = literals.next(input)?;
            let index = if literal_map.trees == 1 {
                0
            } else {
                let ctx = context::literal(modes[block], out.last(1), out.last(2));
                literal_map.index(64 * block + ctx)
            };
            out.push(literal_trees[index].symbol(input)? as u8)?;
        }
        if remaining == 0 {
            break;
        }
        let code = if command < 128 {
            0
        } else {
            let ctx = (copy - 2).min(3);
            let index = distance_map.index(4 * distances.next(input)? + ctx);
            distance_trees[index].symbol(input)?
        };
        let back = distance(input, code, recent, direct, postfix)?;
        let available = out.available();
        if back > available {
            let mut scratch = [0; 37];
            let word = dictionary::word(copy, back - available - 1, &mut scratch, input.fuel)?;
            remaining = remaining.checked_sub(word.len()).ok_or(BlockLength)?;
            out.write(word)?;
        } else {
            remaining = remaining.checked_sub(copy).ok_or(BlockLength)?;
            if code != 0 {
                recent.rotate_right(1);
                recent[0] = back;
            }
            out.copy(back, copy)?;
        }
    }
    literals.finish()?;
    commands.finish()?;
    distances.finish()
}
