use crate::{BudgetError, Fuel, Result};
use alloc::vec::Vec;
use core::ops::Range;
use weavon_base::{BoundedBuf, BoundedVec, try_reserve_exact};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Edits {
    pub added: u32,
    pub deleted: u32,
    pub changed: u32,
    pub moved: u32,
    pub distance: u32,
}

impl Edits {
    fn reverse(self) -> Self {
        Self {
            added: self.deleted,
            deleted: self.added,
            ..self
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Score {
    pub exact: bool,
    pub blocks: Edits,
    pub words: Edits,
    pub similarity_bp: u16,
}

impl Score {
    pub fn reverse(self) -> Self {
        Self {
            blocks: self.blocks.reverse(),
            words: self.words.reverse(),
            ..self
        }
    }
    pub fn distance(self) -> u64 {
        u64::from(self.blocks.distance) + u64::from(self.words.distance)
    }
    pub(crate) fn identical() -> Self {
        Self {
            exact: true,
            blocks: Edits::default(),
            words: Edits::default(),
            similarity_bp: 10000,
        }
    }
}

pub(crate) struct Text {
    data: Vec<u8>,
    words: Vec<Range<u32>>,
    blocks: Vec<Range<u32>>,
}

fn character_token(c: char) -> bool {
    matches!(c as u32,
        0x0e00..=0x0eff | 0x1000..=0x109f | 0x1780..=0x17ff | 0x19e0..=0x19ff
        | 0x3005..=0x3007 | 0x3040..=0x30ff | 0x31f0..=0x31ff
        | 0x3400..=0x4dbf | 0x4e00..=0x9fff | 0xa9e0..=0xa9ff | 0xaa60..=0xaa7f
        | 0xf900..=0xfaff | 0xff66..=0xff9f | 0x116d0..=0x116ff
        | 0x1aff0..=0x1afff | 0x1b000..=0x1b16f
        | 0x20000..=0x2a6df | 0x2a700..=0x2ee5f | 0x2f800..=0x2fa1f
        | 0x30000..=0x3347f)
}

impl Text {
    pub fn new(text: &str, fuel: &mut Fuel) -> Result<Self> {
        if text.len() > u32::MAX as usize / 2 {
            return Err(BudgetError::Overflow.into());
        }
        fuel.step(text.len())?;
        let mut data = BoundedBuf::new();
        let mut words = BoundedVec::new();
        let mut blocks = BoundedVec::new();
        for line in text.lines() {
            let start = data.len() as u32;
            for word in line.split_whitespace() {
                if data.len() > start as usize {
                    data.push(b' ', fuel)?;
                }
                let at = data.len() as u32;
                data.extend_from_slice(word.as_bytes(), fuel)?;
                let mut start_word = at;
                if !word.is_ascii() {
                    for (offset, c) in word.char_indices().filter(|&(_, c)| character_token(c)) {
                        let pos = at + offset as u32;
                        if start_word < pos {
                            words.push(start_word..pos, fuel)?;
                        }
                        start_word = pos + c.len_utf8() as u32;
                        words.push(pos..start_word, fuel)?;
                    }
                }
                if start_word < data.len() as u32 {
                    words.push(start_word..data.len() as u32, fuel)?;
                }
            }
            if data.len() > start as usize {
                blocks.push(start..data.len() as u32, fuel)?;
            }
        }
        Ok(Self {
            data: data.into_vec(),
            words: words.into_vec(),
            blocks: blocks.into_vec(),
        })
    }
    fn units(&self, words: bool) -> Units<'_> {
        Units {
            data: &self.data,
            ranges: if words { &self.words } else { &self.blocks },
        }
    }
}

struct Units<'a> {
    data: &'a [u8],
    ranges: &'a [Range<u32>],
}

impl Units<'_> {
    fn get(&self, i: usize) -> &[u8] {
        let r = &self.ranges[i];
        &self.data[r.start as usize..r.end as usize]
    }
}

#[derive(Default, Clone, Copy)]
struct Cell {
    distance: u32,
    subsequence: u32,
    paired: bool,
}

#[derive(Default)]
pub(crate) struct Scratch(Vec<Cell>);

impl Scratch {
    fn diff(&mut self, a: Units<'_>, b: Units<'_>, fuel: &mut Fuel) -> Result<Edits> {
        let (mut n, mut m) = (a.ranges.len(), b.ranges.len());
        fuel.step(n + m)?;
        let mut start = 0;
        while start < n.min(m) {
            fuel.step(a.get(start).len().min(b.get(start).len()))?;
            if a.get(start) != b.get(start) {
                break;
            }
            start += 1;
        }
        while n > start && m > start {
            fuel.step(a.get(n - 1).len().min(b.get(m - 1).len()))?;
            if a.get(n - 1) != b.get(m - 1) {
                break;
            }
            n -= 1;
            m -= 1;
        }
        n -= start;
        m -= start;
        if n == 0 || m == 0 {
            return Ok(Edits {
                added: m as u32,
                deleted: n as u32,
                distance: (m + n) as u32,
                ..Edits::default()
            });
        }
        fuel.step(n.checked_mul(m).ok_or(BudgetError::Overflow)?)?;
        let row = &mut self.0;
        row.clear();
        try_reserve_exact(row, m + 1, fuel)?;
        row.extend((0..=m).map(|j| Cell {
            distance: j as u32,
            ..Cell::default()
        }));
        let mut common = 0;
        for i in 0..n {
            let x = a.get(start + i);
            let mut diagonal = row[0];
            row[0].distance += 1;
            let mut paired = false;
            for j in 1..=m {
                let y = b.get(start + j - 1);
                let above = row[j];
                let left = row[j - 1];
                let cell = &mut row[j];
                if x.len() == y.len() {
                    fuel.step(x.len())?;
                }
                if x == y {
                    cell.distance = diagonal.distance;
                    cell.subsequence = diagonal.subsequence + 1;
                    if !paired && !above.paired {
                        common += 1;
                        paired = true;
                        cell.paired = true;
                    }
                } else {
                    cell.distance = diagonal.distance.min(above.distance).min(left.distance) + 1;
                    cell.subsequence = above.subsequence.max(left.subsequence);
                }
                diagonal = above;
            }
        }
        Ok(Edits {
            added: m.saturating_sub(n) as u32,
            deleted: n.saturating_sub(m) as u32,
            changed: n.min(m) as u32 - common,
            moved: common - row[m].subsequence,
            distance: row[m].distance,
        })
    }

    pub fn score(&mut self, a: &Text, b: &Text, fuel: &mut Fuel) -> Result<Score> {
        let blocks = self.diff(a.units(false), b.units(false), fuel)?;
        let words = self.diff(a.units(true), b.units(true), fuel)?;
        let size =
            a.blocks.len().max(b.blocks.len()) as u64 + a.words.len().max(b.words.len()) as u64;
        let distance = u64::from(blocks.distance) + u64::from(words.distance);
        let similarity_bp = ((size - distance) * 10000)
            .checked_div(size)
            .unwrap_or(10000) as u16;
        Ok(Score {
            exact: false,
            blocks,
            words,
            similarity_bp,
        })
    }
}
