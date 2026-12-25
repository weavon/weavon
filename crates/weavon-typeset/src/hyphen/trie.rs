//! The hyphenation patterns of one language as a trie, and its packed form.
//!
//! `build.rs` packs with this file and the layout unpacks with it, so the two
//! sides make the same predictions.

use std::hint::select_unpredictable;

/// The start or the end of a word. It comes before the letters of a language.
pub(crate) const BORDER: u8 = 0;

/// The number of the first letter after `z`. The letter `a` has the number 1.
pub(crate) const LETTERS: u8 = 27;

/// The least number of letters before a break.
pub(crate) const MIN_BEFORE_BREAK: usize = 2;

/// The largest number of letters in a pattern.
pub(crate) const MAX_LETTERS: usize = 40;

/// The number of a letter that does not exist.
pub(crate) const NO_LETTER: u8 = 63;

/// The letters a, e, i, o, u and y.
const VOWELS: u64 = 0x0220_8222;

/// A start of some patterns. Its children have consecutive numbers, and its
/// levels end at the first level of the next node.
#[derive(Clone, Copy)]
struct Node {
    letters: u64,
    children: u32,
    levels: u32,
}

/// A trie with its nodes in the order of their depth.
#[derive(Default)]
pub(crate) struct Trie {
    nodes: Vec<Node>,
    /// Places in a pattern with the level of each place.
    levels: Vec<(u8, u8)>,
}

impl Trie {
    fn child(&self, node: u32, letter: u8) -> Option<u32> {
        let node = self.nodes.as_slice().get(node as usize)?;
        let below = node.letters & ((1 << letter) - 1);
        ((node.letters >> letter) & 1 != 0).then(|| node.children + below.count_ones())
    }

    /// Raises each entry of `levels` to the highest level that a pattern in
    /// `letters` has before the letter of that entry.
    pub(crate) fn raise_levels(&self, letters: &[u8], levels: &mut [u8]) {
        for start in 0..letters.len() {
            let mut node = 0;
            for &letter in letters.get(start..).unwrap_or_default() {
                let Some(child) = self.child(node, letter) else {
                    break;
                };
                node = child;
                let first = |node: u32| {
                    let node = self.nodes.get(node as usize);
                    node.map_or(self.levels.len(), |node| node.levels as usize)
                };
                let found = self.levels.get(first(node)..first(node + 1));
                for &(place, level) in found.unwrap_or_default() {
                    if let Some(slot) = levels.get_mut(start + usize::from(place)) {
                        *slot = level.max(*slot);
                    }
                }
            }
        }
    }
}

/// What a packer writes for one node. An unpacker has no use for it.
#[derive(Default)]
pub(crate) struct Wanted {
    pub(crate) letters: u64,
    pub(crate) levels: Vec<u8>,
}

/// Reads or writes the decisions that make a trie.
pub(crate) trait Coder {
    /// Reads or writes one decision. Its chance to be true is `chance` in 65,536.
    fn code(&mut self, chance: u32, wanted: bool) -> bool;

    fn wanted(&self, letters: &[u8]) -> Wanted;
}

/// The chance of a true decision, and the number of decisions behind it.
#[derive(Clone, Copy)]
struct Chance {
    value: u16,
    count: u16,
}

impl Chance {
    /// Moves the chance to the new decision, by less after each decision.
    #[inline(always)]
    fn learn(&mut self, bit: bool) {
        self.count += u16::from(self.count < 250);
        let steps = i32::from(self.count) * 2 + 1;
        let value = i32::from(self.value);
        let goal = if bit { 0xFFFF } else { 0 };
        self.value = (value + (goal - value) * 2 / steps) as u16;
    }
}

/// Packs small numbers into the key of a context.
macro_rules! key {
    ([$($field:expr),+]) => {{
        let key = 0u64;
        $(
            let field: u8 = $field;
            let key = (key << 7) | u64::from(field);
        )+
        key
    }};
}

pub(crate) struct Model<C> {
    pub(crate) coder: C,
    chances: Vec<Chance>,
    shift: u32,
}

impl<C: Coder> Model<C> {
    /// Makes a model with 2 to the power of `size` slots for its contexts, and
    /// slots for the last group of decisions.
    pub(crate) fn new(coder: C, size: u32) -> Self {
        let unknown = Chance {
            value: 0x8000,
            count: 0,
        };
        Self {
            coder,
            chances: vec![unknown; (1 << size) + 64],
            shift: u64::BITS - size,
        }
    }

    /// Codes a number, first the count of its binary digits and then the digits.
    /// The numbers of a `kind` have similar sizes.
    pub(crate) fn number(&mut self, kind: u8, wanted: u32) -> u32 {
        let wanted = wanted + 1;
        let mut digits = 0;
        while self.decide(
            key!([13, kind, digits]),
            key!([13, kind, digits]),
            0,
            wanted >> digits > 1,
        ) {
            digits += 1;
        }
        let mut number = 1;
        for place in (0..digits).rev() {
            let high = (number as u8).min(63);
            let context = key!([14, kind, digits, place, high]);
            let digit = self.decide(context, context, 0, (wanted >> place) & 1 != 0);
            number = (number << 1) | u32::from(digit);
        }
        number - 1
    }

    /// Codes one decision with the mean of the chances in two contexts. `at` is
    /// its place in a group of up to 64 decisions that share their contexts. The
    /// slots of a group are neighbours, so most of them are in the cache.
    #[inline(never)]
    fn decide(&mut self, first: u64, second: u64, at: u8, wanted: bool) -> bool {
        let first = self.slot(first) + usize::from(at);
        let second = self.slot(second) + usize::from(at);
        let chances = self.chances.as_mut_slice();
        let (a, b) = (chances[first], chances[second]);
        let chance = if a.count == 0 {
            b.value
        } else if b.count == 0 {
            a.value
        } else {
            u16::midpoint(a.value, b.value)
        };
        let bit = self.coder.code(chance.into(), wanted);
        chances[first].learn(bit);
        chances[second].learn(bit);
        bit
    }

    #[inline(always)]
    fn slot(&self, context: u64) -> usize {
        (context.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> self.shift) as usize
    }

    /// Codes the levels of the pattern `letters`, and returns `known` with them.
    /// A level is higher than the known level that the shorter patterns give to
    /// its place.
    fn levels(&mut self, trie: &mut Trie, letters: &[u8], wanted: &[u8], known: Levels) -> Levels {
        let mut levels = known;
        let highest = (0..16).map(|place| known.at(place)).max();
        let highest = highest.unwrap_or_default();
        let length = letters.len() as u8;
        let (mut last, mut seen) = (0, 0);
        let start = if letters.first() == Some(&BORDER) {
            MIN_BEFORE_BREAK + 1
        } else {
            0
        };
        let around = letters.iter().copied().chain([NO_LETTER]);
        let mut before = NO_LETTER;
        for (place, after) in around.enumerate() {
            let left = std::mem::replace(&mut before, after);
            if place < start {
                continue;
            }
            let wanted = wanted.get(place).copied().unwrap_or_default();
            let place = place as u8;
            let below = known.at(place);
            if !(seen == 0 && place == length)
                && !self.decide(
                    key!([1, length, highest, seen]),
                    key!([2, left, after]),
                    place.min(5) * 10 + below,
                    wanted != 0,
                )
            {
                continue;
            }
            let mut level = below + 1;
            while level < 9
                && !self.decide(
                    key!([3, below, length, place]),
                    key!([4, below, highest, last, length]),
                    level,
                    wanted == level,
                )
            {
                level += 1;
            }
            trie.levels.push((place, level));
            levels = levels.highest(Levels::one(place, level));
            last = level;
            seen = (seen + 1).min(2);
        }
        levels
    }
}

/// The levels of the first 16 places of some letters, with 4 bits for each.
#[derive(Clone, Copy, Default)]
struct Levels(u64);

impl Levels {
    fn one(place: u8, level: u8) -> Self {
        Self(level.into()).after(place)
    }

    fn at(self, place: u8) -> u8 {
        let levels = self.0.checked_shr(4 * u32::from(place));
        levels.unwrap_or_default() as u8 & 15
    }

    /// The same levels after `letters` more letters.
    fn after(self, letters: u8) -> Self {
        let levels = self.0.checked_shl(4 * u32::from(letters));
        Self(levels.unwrap_or_default())
    }

    fn highest(self, other: Self) -> Self {
        let (mut levels, mut rest) = (self.0, other.0);
        while rest != 0 {
            let place = 15 << (rest.trailing_zeros() & !3);
            levels = (levels & !place) | (levels & place).max(rest & place);
            rest &= !place;
        }
        Self(levels)
    }
}

/// The way to a node that is not yet in the trie.
struct Way {
    parent: u32,
    letter: u8,
    /// The number of letters before the letters of `suffix`.
    skipped: u8,
    /// The node of the longest part of the letters that ends with them.
    suffix: u32,
    /// The levels that all patterns inside the letters give.
    levels: Levels,
}

impl Way {
    /// The way from `node` to its child with `letter`.
    fn new(trie: &Trie, ways: &[Way], node: usize, letter: u8) -> Self {
        let (mut suffix, mut skipped, mut at) = (0, 0, node);
        while let Some(way) = ways.get(at).filter(|_| at != 0) {
            skipped += way.skipped;
            if let Some(child) = trie.child(way.suffix, letter) {
                suffix = child;
                break;
            }
            at = way.suffix as usize;
        }
        Self {
            parent: node as u32,
            letter,
            skipped: if at == 0 { skipped + 1 } else { skipped },
            suffix,
            levels: Levels::default(),
        }
    }
}

/// Reads or writes a trie with letter numbers below `letters` through `coder`.
/// Shorter patterns come first, because they predict the levels of a longer one.
pub(crate) fn code<C: Coder>(coder: C, letters: u8, size: u32) -> (Trie, C) {
    let mut model = Model::new(coder, size);
    let mut trie = Trie::default();
    let mut ways = vec![Way {
        parent: 0,
        letter: BORDER,
        skipped: 0,
        suffix: 0,
        levels: Levels::default(),
    }];
    let mut node = 0;
    while let Some(way) = ways.get(node) {
        let mut path = [NO_LETTER; MAX_LETTERS];
        let mut start = MAX_LETTERS;
        let mut at = node;
        for slot in path.iter_mut().rev() {
            let Some(way) = ways.as_slice().get(at).filter(|_| at != 0) else {
                break;
            };
            *slot = way.letter;
            at = way.parent as usize;
            start -= 1;
        }
        let [.., before, last] = path;
        let path = &path[start..];
        let length = path.len() as u8;
        let wanted = model.coder.wanted(path);
        let tail = trie.nodes.get(way.suffix as usize);
        let tail_letters = tail.filter(|_| way.skipped == 1).map(|node| node.letters);
        let tail_count = tail_letters.map_or(9, |letters| letters.count_ones().min(3) as u8);

        let first_level = trie.levels.len() as u32;
        let known = |node: u32| {
            ways.get(node as usize)
                .map_or(Levels::default(), |way| way.levels)
        };
        let mut levels = known(way.parent).highest(known(way.suffix).after(way.skipped));
        let mut more = true;
        if node != 0 {
            more = model.decide(
                key!([5, length, tail_count]),
                key!([6, length, last]),
                0,
                wanted.letters != 0,
            );
            if !more
                || model.decide(
                    key!([7, length, tail_count]),
                    key!([8, length, last]),
                    0,
                    !wanted.levels.is_empty(),
                )
            {
                levels = model.levels(&mut trie, path, &wanted.levels, levels);
            }
        }

        if let Some(way) = ways.get_mut(node) {
            way.levels = levels;
        }
        let children = ways.len() as u32;
        let mut found = 0u64;
        let mut open = (1u64 << letters) - 1;
        let mut previous = NO_LETTER;
        while more {
            let next = (wanted.letters & open).trailing_zeros();
            let mut half = 0x0000_0000_FFFF_FFFF_u64;
            let mut tree = 1u8;
            for step in (0..6).rev() {
                let (low, high) = (open & half, open & !half);
                let bit = low == 0
                    || high != 0 && {
                        let tail = tail_letters.map_or(0, |letters| {
                            1 + 2 * u8::from(letters & low != 0) + 4 * u8::from(letters & high != 0)
                        });
                        model.decide(
                            key!([
                                9,
                                last,
                                previous >> 1,
                                u8::from((VOWELS >> before) & 1 != 0)
                            ]),
                            key!([10, previous, tail, length.min(7)]),
                            tree,
                            (next >> step) & 1 != 0,
                        )
                    };
                open = if bit { high } else { low };
                tree = (tree << 1) | u8::from(bit);
                half ^= half << ((1 << step) >> 1);
            }
            let letter = tree & 63;
            found |= 1 << letter;
            ways.push(Way::new(&trie, &ways, node, letter));
            previous = letter;
            open = (1u64 << letters) - (2 << letter);
            more = open != 0
                && model.decide(
                    key!([11, length, found.count_ones().min(6) as u8, letter]),
                    key!([
                        12,
                        length,
                        found.count_ones().min(3) as u8,
                        tail_count,
                        letter >> 3
                    ]),
                    0,
                    wanted.letters & open != 0,
                );
        }
        trie.nodes.push(Node {
            letters: found,
            children,
            levels: first_level,
        });
        node += 1;
    }
    (trie, model.coder)
}

pub(crate) struct Unpacker<'a> {
    low: u32,
    high: u32,
    value: u32,
    rest: std::slice::Iter<'a, u8>,
}

impl<'a> Unpacker<'a> {
    pub(crate) fn new(data: &'a [u8]) -> Self {
        let mut unpacker = Self {
            low: 0,
            high: u32::MAX,
            value: 0,
            rest: data.iter(),
        };
        for _ in 0..4 {
            unpacker.next_byte();
        }
        unpacker
    }

    fn next_byte(&mut self) {
        let byte = self.rest.next().copied().unwrap_or(u8::MAX);
        self.value = (self.value << 8) | u32::from(byte);
    }
}

/// The last value of the range that belongs to a true decision.
pub(crate) fn split(low: u32, high: u32, chance: u32) -> u32 {
    low + ((u64::from(high - low) * u64::from(chance)) >> 16) as u32
}

impl Coder for Unpacker<'_> {
    fn code(&mut self, chance: u32, _: bool) -> bool {
        let last = split(self.low, self.high, chance);
        let bit = self.value <= last;
        self.high = select_unpredictable(bit, last, self.high);
        self.low = select_unpredictable(bit, self.low, last.wrapping_add(1));
        while (self.low ^ self.high) >> 24 == 0 {
            self.low <<= 8;
            self.high = (self.high << 8) | 0xFF;
            self.next_byte();
        }
        bit
    }

    fn wanted(&self, _: &[u8]) -> Wanted {
        Wanted::default()
    }
}
