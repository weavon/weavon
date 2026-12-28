use super::Barcode;
use crate::VectorError;

const QUIET: u32 = 4;

/// How much damage a QR symbol tolerates.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum QrLevel {
    /// About one part in 14 of the symbol.
    L,
    /// About one part in 7 of the symbol.
    #[default]
    M,
    /// About a quarter of the symbol.
    Q,
    /// About three tenths of the symbol.
    H,
}

/// The number of digits that version 40 holds at level L.
const MAX_CHARACTERS: usize = 7089;

#[rustfmt::skip]
const BLOCK_ECC: [[u8; 40]; 4] = [
    [7, 10, 15, 20, 26, 18, 20, 24, 30, 18, 20, 24, 26, 30, 22, 24, 28, 30, 28, 28,
     28, 28, 30, 30, 26, 28, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30],
    [10, 16, 26, 18, 24, 16, 18, 22, 22, 26, 30, 22, 22, 24, 24, 28, 28, 26, 26, 26,
     26, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28],
    [13, 22, 18, 26, 18, 24, 18, 22, 20, 24, 28, 26, 24, 20, 30, 24, 28, 28, 26, 30,
     28, 30, 30, 30, 30, 28, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30],
    [17, 28, 22, 16, 22, 28, 26, 26, 24, 28, 24, 28, 22, 24, 24, 30, 28, 28, 26, 28,
     30, 24, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30],
];

#[rustfmt::skip]
const BLOCKS: [[u8; 40]; 4] = [
    [1, 1, 1, 1, 1, 2, 2, 2, 2, 4, 4, 4, 4, 4, 6, 6, 6, 6, 7, 8,
     8, 9, 9, 10, 12, 12, 12, 13, 14, 15, 16, 17, 18, 19, 19, 20, 21, 22, 24, 25],
    [1, 1, 1, 2, 2, 4, 4, 4, 5, 5, 5, 8, 9, 9, 10, 10, 11, 13, 14, 16,
     17, 17, 18, 20, 21, 23, 25, 26, 28, 29, 31, 33, 35, 37, 38, 40, 43, 45, 47, 49],
    [1, 1, 2, 2, 4, 4, 6, 6, 8, 8, 8, 10, 12, 16, 12, 17, 16, 18, 21, 20,
     23, 23, 25, 27, 29, 34, 34, 35, 38, 40, 43, 45, 48, 51, 53, 56, 59, 62, 65, 68],
    [1, 1, 2, 4, 4, 4, 5, 6, 8, 8, 11, 11, 16, 16, 18, 16, 19, 21, 25, 25,
     25, 34, 30, 32, 35, 37, 40, 42, 45, 48, 51, 54, 57, 60, 63, 66, 70, 74, 77, 81],
];

#[derive(Clone, Copy)]
struct Layout {
    version: usize,
    level: QrLevel,
    blocks: usize,
    block_ecc: usize,
    codewords: usize,
}

impl Layout {
    fn new(version: usize, level: QrLevel) -> Option<Self> {
        let column = version.checked_sub(1)?;
        let entry = |table: &[[u8; 40]; 4]| {
            let row = table.get(level as usize)?;
            row.get(column).map(|value| usize::from(*value))
        };
        Some(Self {
            version,
            level,
            blocks: entry(&BLOCKS)?,
            block_ecc: entry(&BLOCK_ECC)?,
            codewords: Grid::with_function_patterns(version).free_modules() / 8,
        })
    }

    fn data_codewords(self) -> usize {
        self.codewords - self.blocks * self.block_ecc
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Numeric,
    Alphanumeric,
    Byte,
}

const ALPHANUMERIC: &[u8; 45] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ $%*+-./:";

fn alphanumeric_value(byte: u8) -> Option<u32> {
    let index = ALPHANUMERIC.iter().position(|known| *known == byte)?;
    Some(index as u32)
}

impl Mode {
    fn of(data: &[u8]) -> Self {
        if data.is_empty() {
            Self::Byte
        } else if data.iter().all(u8::is_ascii_digit) {
            Self::Numeric
        } else if data.iter().all(|byte| alphanumeric_value(*byte).is_some()) {
            Self::Alphanumeric
        } else {
            Self::Byte
        }
    }

    fn indicator(self) -> u32 {
        match self {
            Self::Numeric => 1,
            Self::Alphanumeric => 2,
            Self::Byte => 4,
        }
    }

    fn count_bits(self, version: usize) -> u32 {
        let [small, medium, large] = match self {
            Self::Numeric => [10, 12, 14],
            Self::Alphanumeric => [9, 11, 13],
            Self::Byte => [8, 16, 16],
        };
        match version {
            ..=9 => small,
            10..=26 => medium,
            _ => large,
        }
    }

    fn data_bits(self, count: usize) -> usize {
        match self {
            Self::Numeric => count * 10 / 3 + usize::from(!count.is_multiple_of(3)),
            Self::Alphanumeric => count / 2 * 11 + count % 2 * 6,
            Self::Byte => count * 8,
        }
    }
}

struct Bits {
    bytes: Vec<u8>,
    len: usize,
}

impl Bits {
    fn push(&mut self, value: u32, count: u32) {
        for bit in (0..count).rev() {
            if self.len.is_multiple_of(8) {
                self.bytes.push(0);
            }
            if let Some(last) = self.bytes.last_mut() {
                *last |= ((value >> bit & 1) as u8) << (7 - self.len % 8);
            }
            self.len += 1;
        }
    }
}

fn data_codewords(data: &[u8], mode: Mode, layout: Layout) -> Vec<u8> {
    let capacity = layout.data_codewords();
    let mut bits = Bits {
        bytes: Vec::with_capacity(capacity),
        len: 0,
    };
    bits.push(mode.indicator(), 4);
    bits.push(data.len() as u32, mode.count_bits(layout.version));
    match mode {
        Mode::Numeric => {
            for group in data.chunks(3) {
                let digit = |sum: u32, byte: &u8| sum * 10 + u32::from(byte - b'0');
                bits.push(group.iter().fold(0, digit), group.len() as u32 * 3 + 1);
            }
        }
        Mode::Alphanumeric => {
            for group in data.chunks(2) {
                let digit = |sum: u32, byte: &u8| sum * 45 + alphanumeric_value(*byte).unwrap_or(0);
                bits.push(group.iter().fold(0, digit), group.len() as u32 * 5 + 1);
            }
        }
        Mode::Byte => {
            for byte in data {
                bits.push(u32::from(*byte), 8);
            }
        }
    }
    bits.push(0, (capacity * 8 - bits.len).min(4) as u32);
    let padding = [0xEC, 0x11].into_iter().cycle();
    let missing = capacity - bits.bytes.len();
    bits.bytes.extend(padding.take(missing));
    bits.bytes
}

/// Multiplies in the field GF(256) with the polynomial `0x11D`.
fn multiply(a: u8, b: u8) -> u8 {
    (0..8).rev().fold(0_u8, |product, bit| {
        let reduced = (product << 1) ^ if product >> 7 == 1 { 0x1D } else { 0 };
        reduced ^ if b >> bit & 1 == 1 { a } else { 0 }
    })
}

/// Returns the product of `x - 2^i` for `i < degree`, without its first coefficient.
fn generator(degree: usize) -> Vec<u8> {
    let mut coefficients = vec![0; degree];
    if let Some(last) = coefficients.last_mut() {
        *last = 1;
    }
    let mut root = 1;
    for _ in 0..degree {
        let mut higher = 0;
        for coefficient in coefficients.iter_mut().rev() {
            let next = multiply(*coefficient, root) ^ higher;
            higher = std::mem::replace(coefficient, next);
        }
        root = multiply(root, 2);
    }
    coefficients
}

fn error_correction(block: &[u8], generator: &[u8]) -> Vec<u8> {
    let mut remainder = vec![0; generator.len()];
    for byte in block {
        let Some(first) = remainder.first_mut() else {
            break;
        };
        let factor = byte ^ std::mem::take(first);
        remainder.rotate_left(1);
        for (value, coefficient) in remainder.iter_mut().zip(generator) {
            *value ^= multiply(*coefficient, factor);
        }
    }
    remainder
}

fn interleave(data: &[u8], layout: Layout) -> Vec<u8> {
    let generator = generator(layout.block_ecc);
    let short = data.len() / layout.blocks;
    let short_blocks = layout.blocks - data.len() % layout.blocks;
    let (short_data, long_data) = data.split_at(short * short_blocks);
    let blocks: Vec<&[u8]> = short_data
        .chunks(short)
        .chain(long_data.chunks(short + 1))
        .collect();
    let corrections: Vec<Vec<u8>> = blocks
        .iter()
        .map(|block| error_correction(block, &generator))
        .collect();
    let mut out = Vec::with_capacity(layout.codewords);
    for index in 0..=short {
        out.extend(blocks.iter().filter_map(|block| block.get(index)));
    }
    for index in 0..layout.block_ecc {
        out.extend(corrections.iter().filter_map(|block| block.get(index)));
    }
    out
}

fn with_remainder(value: u32, polynomial: u32) -> u32 {
    let degree = polynomial.ilog2();
    let shifted = value << degree;
    let mut remainder = shifted;
    while remainder.checked_ilog2().is_some_and(|high| high >= degree) {
        remainder ^= polynomial << (remainder.ilog2() - degree);
    }
    shifted | remainder
}

fn alignment_positions(version: usize) -> Vec<usize> {
    if version == 1 {
        return Vec::new();
    }
    let gaps = version / 7 + 1;
    let last = version * 4 + 10;
    // The standard has one version with a smaller gap than this rule gives.
    let gap = match version {
        32 => 26,
        _ => (last - 6).div_ceil(gaps).next_multiple_of(2),
    };
    let positions = (0..gaps).rev().map(|index| last - index * gap);
    std::iter::once(6).chain(positions).collect()
}

fn mask_applies(mask: u32, x: usize, y: usize) -> bool {
    let value = match mask {
        0 => (x + y) % 2,
        1 => y % 2,
        2 => x % 3,
        3 => (x + y) % 3,
        4 => (x / 3 + y / 2) % 2,
        5 => x * y % 2 + x * y % 3,
        6 => (x * y % 2 + x * y % 3) % 2,
        _ => ((x + y) % 2 + x * y % 3) % 2,
    };
    value == 0
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Module {
    Free,
    Data(bool),
    Function(bool),
}

impl Module {
    fn is_dark(self) -> bool {
        matches!(self, Self::Data(true) | Self::Function(true))
    }
}

#[derive(Clone)]
struct Grid {
    size: usize,
    modules: Vec<Module>,
}

impl Grid {
    fn set(&mut self, x: usize, y: usize, is_dark: bool) {
        if let Some(module) = self.modules.get_mut(y * self.size + x) {
            *module = Module::Function(is_dark);
        }
    }

    fn free_modules(&self) -> usize {
        let is_free = |module: &&Module| **module == Module::Free;
        self.modules.iter().filter(is_free).count()
    }

    fn draw_rings(&mut self, x: usize, y: usize, rings: &[bool]) {
        for (distance, dark) in rings.iter().enumerate().rev() {
            for row in y.saturating_sub(distance)..=(y + distance).min(self.size - 1) {
                for column in x.saturating_sub(distance)..=(x + distance).min(self.size - 1) {
                    self.set(column, row, *dark);
                }
            }
        }
    }

    fn with_function_patterns(version: usize) -> Self {
        let size = version * 4 + 17;
        let mut grid = Self {
            size,
            modules: vec![Module::Free; size * size],
        };
        for index in 0..size {
            grid.set(6, index, index % 2 == 0);
            grid.set(index, 6, index % 2 == 0);
        }
        for (x, y) in [(3, 3), (size - 4, 3), (3, size - 4)] {
            grid.draw_rings(x, y, &[true, true, false, true, false]);
        }
        let positions = alignment_positions(version);
        for y in &positions {
            for x in &positions {
                let is_near_finder =
                    (*x == 6 && (*y == 6 || *y == size - 7)) || (*y == 6 && *x == size - 7);
                if !is_near_finder {
                    grid.draw_rings(*x, *y, &[true, false, true]);
                }
            }
        }
        if version >= 7 {
            let bits = with_remainder(version as u32, 0x1F25);
            for index in 0..18 {
                let is_dark = bits >> index & 1 == 1;
                let (long, short) = (index / 3, size - 11 + index % 3);
                grid.set(long, short, is_dark);
                grid.set(short, long, is_dark);
            }
        }
        grid.draw_format(0);
        grid.set(8, size - 8, true);
        grid
    }

    fn draw_format(&mut self, bits: u32) {
        let size = self.size;
        for index in 0..15 {
            let is_dark = bits >> index & 1 == 1;
            let (row, column) = match index {
                0..=5 => (index, 8),
                6 | 7 => (index + 1, 8),
                8 => (8, 7),
                _ => (8, 14 - index),
            };
            self.set(column, row, is_dark);
            if index < 8 {
                self.set(size - 1 - index, 8, is_dark);
            } else {
                self.set(8, size - 15 + index, is_dark);
            }
        }
    }

    fn draw_codewords(&mut self, codewords: &[u8]) {
        let bits = codewords
            .iter()
            .flat_map(|byte| (0..8).rev().map(move |bit| byte >> bit & 1));
        let mut bits = bits.map(|bit| bit == 1);
        // The vertical timing pattern in column 6 is not part of a pair.
        let rights = (1..self.size).rev().step_by(2);
        for (pair, right) in rights.enumerate() {
            let right = if right <= 6 { right - 1 } else { right };
            for step in 0..self.size {
                let y = if pair % 2 == 0 {
                    self.size - 1 - step
                } else {
                    step
                };
                for x in [right, right - 1] {
                    if let Some(module) = self.modules.get_mut(y * self.size + x)
                        && *module == Module::Free
                    {
                        *module = Module::Data(bits.next().unwrap_or(false));
                    }
                }
            }
        }
    }

    fn masked(&self, mask: u32, level: QrLevel) -> Self {
        let mut grid = self.clone();
        for (index, module) in grid.modules.iter_mut().enumerate() {
            if let Module::Data(is_dark) = module {
                *is_dark ^= mask_applies(mask, index % self.size, index / self.size);
            }
        }
        let level = match level {
            QrLevel::L => 1,
            QrLevel::M => 0,
            QrLevel::Q => 3,
            QrLevel::H => 2,
        };
        grid.draw_format(with_remainder(level << 3 | mask, 0x537) ^ 0x5412);
        grid
    }

    fn penalty(&self) -> usize {
        let size = self.size;
        let dark: Vec<bool> = self.modules.iter().map(|module| module.is_dark()).collect();
        let at = |x: usize, y: usize| dark.get(y * size + x).copied().unwrap_or(false);
        let mut penalty = 0;
        for line in 0..size {
            let row: Vec<bool> = (0..size).map(|index| at(index, line)).collect();
            let column: Vec<bool> = (0..size).map(|index| at(line, index)).collect();
            penalty += line_penalty(&row) + line_penalty(&column);
        }
        for y in 1..size {
            for x in 1..size {
                let corner = at(x, y);
                let is_block = [at(x - 1, y), at(x, y - 1), at(x - 1, y - 1)] == [corner; 3];
                penalty += 3 * usize::from(is_block);
            }
        }
        let count = dark.iter().filter(|dark| **dark).count();
        let steps = (count * 20).abs_diff(dark.len() * 10) / dark.len();
        penalty + 10 * steps
    }
}

fn line_penalty(line: &[bool]) -> usize {
    const FINDER: [bool; 7] = [true, false, true, true, true, false, true];
    const LIGHT: [bool; 4] = [false; 4];
    let runs = line.chunk_by(|a, b| a == b).map(<[bool]>::len);
    let runs: usize = runs.filter(|len| *len >= 5).map(|len| len - 2).sum();
    let finders = line.windows(11).filter(|window| {
        let starts = window.starts_with(&FINDER) && window.ends_with(&LIGHT);
        starts || (window.starts_with(&LIGHT) && window.ends_with(&FINDER))
    });
    runs + 40 * finders.count()
}

/// Encodes `data` as a QR symbol of the smallest version that holds it.
///
/// Digits, and upper case letters with the characters `$%*+-./:` and space,
/// use the shorter numeric and alphanumeric modes. All other data uses the byte
/// mode. Scanners read text in the byte mode as UTF-8.
///
/// # Errors
///
/// [`VectorError::LimitExceeded`] when `data` does not fit in version 40.
pub fn qr(data: &[u8], level: QrLevel) -> Result<Barcode, VectorError> {
    let mode = Mode::of(data);
    let layout = (1..=40)
        .filter(|_| data.len() <= MAX_CHARACTERS)
        .filter_map(|version| Layout::new(version, level))
        .find(|layout| {
            let header = 4 + mode.count_bits(layout.version) as usize;
            header + mode.data_bits(data.len()) <= layout.data_codewords() * 8
        })
        .ok_or(VectorError::LimitExceeded("qr_capacity"))?;
    let codewords = interleave(&data_codewords(data, mode, layout), layout);
    let mut grid = Grid::with_function_patterns(layout.version);
    grid.draw_codewords(&codewords);
    let grid = (0..8)
        .map(|mask| grid.masked(mask, layout.level))
        .min_by_key(Grid::penalty)
        .unwrap_or(grid);

    let mut dark = Vec::new();
    for (row, y) in grid.modules.chunks(grid.size).zip(QUIET..) {
        let mut x = QUIET;
        for run in row.chunk_by(|a, b| a.is_dark() == b.is_dark()) {
            let width = run.len() as u32;
            if run.first().is_some_and(|module| module.is_dark()) {
                dark.push([x, y, width, 1]);
            }
            x += width;
        }
    }
    let side = grid.size as u32 + 2 * QUIET;
    Ok(Barcode {
        width: side,
        height: side,
        dark,
    })
}
