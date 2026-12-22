//! The font metrics of a TFM file, as "The METAFONTbook" and the program
//! TFtoPL describe the format.

use crate::budget::{Meter, MeteredVec};
use crate::error::Halt;
use crate::scaled::Scaled;

/// The size at which a program loads a font.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FontSize {
    At(Scaled),
    /// Thousandths of the design size.
    Scaled(i32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tag {
    None,
    /// The first command of the ligature and kern program.
    Program(u8),
    /// The next larger character.
    Larger(u8),
    /// The recipe of a character that can grow.
    Extensible(u8),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CharInfo {
    pub(crate) width: Scaled,
    pub(crate) height: Scaled,
    pub(crate) depth: Scaled,
    pub(crate) italic: Scaled,
    pub(crate) tag: Tag,
}

#[derive(Debug, Clone, Copy)]
struct CharRow {
    width: u8,
    height: u8,
    depth: u8,
    italic: u8,
    tag: Tag,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Recipe {
    pub(crate) top: Option<u8>,
    pub(crate) middle: Option<u8>,
    pub(crate) bottom: Option<u8>,
    pub(crate) repeated: u8,
}

/// The result of a ligature and kern command for a pair of characters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Pair {
    Kern(Scaled),
    Ligature(LigatureOp),
}

/// The ligature commands of the METAFONT primitive `ligtable`. The cursor is
/// between the two characters of the pair.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LigatureOp {
    pub(crate) code: u8,
    pub(crate) keeps_left: bool,
    pub(crate) keeps_right: bool,
    /// The number of characters that the cursor moves over after the command.
    pub(crate) moves: u8,
}

#[derive(Debug)]
pub(crate) struct Metrics {
    first: usize,
    chars: MeteredVec<CharRow>,
    widths: MeteredVec<Scaled>,
    heights: MeteredVec<Scaled>,
    depths: MeteredVec<Scaled>,
    italics: MeteredVec<Scaled>,
    program: MeteredVec<[u8; 4]>,
    kerns: MeteredVec<Scaled>,
    recipes: MeteredVec<Recipe>,
    pub(crate) size: Scaled,
    pub(crate) design_size: Scaled,
    /// The character that acts as the right boundary of each word.
    pub(crate) boundary: Option<u8>,
    /// The boundary character, when the font has a real character with the
    /// same code. No ligature with the real character uses the program of the
    /// boundary.
    pub(crate) false_boundary: Option<u8>,
    left_program: Option<usize>,
}

const MIN_DIMENS: usize = 7;
const STOP: u8 = 128;
const KERN: u8 = 128;

struct Reader<'a> {
    words: std::slice::Iter<'a, [u8; 4]>,
}

impl Reader<'_> {
    fn word(&mut self) -> Option<[u8; 4]> {
        self.words.next().copied()
    }
}

/// Changes the numbers of a file to sizes. Each number has 20 bits after the
/// point, and the result has the rounding of TeX.
#[derive(Clone, Copy)]
struct Scale {
    size: i64,
    alpha: i64,
    beta: i64,
}

impl Scale {
    fn new(size: Scaled) -> Self {
        let mut size = i64::from(size.0);
        let mut alpha = 16;
        while size >= 1 << 23 {
            size /= 2;
            alpha *= 2;
        }
        Scale {
            size,
            alpha: alpha * size,
            beta: 256 / alpha,
        }
    }

    fn apply(self, word: [u8; 4]) -> Option<Scaled> {
        let [sign, high, middle, low] = word.map(i64::from);
        let size =
            ((low * self.size / 256 + middle * self.size) / 256 + high * self.size) / self.beta;
        let size = match sign {
            0 => size,
            255 => size - self.alpha,
            _ => return None,
        };
        i32::try_from(size).ok().map(Scaled)
    }
}

/// The largest size of a font is less than 2048 points.
pub(crate) const MAX_FONT_SIZE: i32 = 1 << 27;

impl CharInfo {
    pub(crate) const NONE: CharInfo = CharInfo {
        width: Scaled::ZERO,
        height: Scaled::ZERO,
        depth: Scaled::ZERO,
        italic: Scaled::ZERO,
        tag: Tag::None,
    };
}

impl Metrics {
    /// The metrics of `\nullfont`, which has no characters.
    pub(crate) fn empty(meter: &Meter) -> Metrics {
        Metrics {
            first: 0,
            chars: MeteredVec::new(meter),
            widths: MeteredVec::new(meter),
            heights: MeteredVec::new(meter),
            depths: MeteredVec::new(meter),
            italics: MeteredVec::new(meter),
            program: MeteredVec::new(meter),
            kerns: MeteredVec::new(meter),
            recipes: MeteredVec::new(meter),
            size: Scaled::ZERO,
            design_size: Scaled::ZERO,
            boundary: None,
            false_boundary: None,
            left_program: None,
        }
    }

    /// Removes the ligatures and the kerns of the font.
    pub(crate) fn remove_ligatures(&mut self) {
        for row in self.chars.iter_mut() {
            if matches!(row.tag, Tag::Program(_)) {
                row.tag = Tag::None;
            }
        }
        self.boundary = None;
        self.left_program = None;
    }

    /// Makes each character wider.
    pub(crate) fn widen(&mut self, size: Scaled) {
        // The width 0 belongs to the characters that the font does not have.
        self.widths
            .iter_mut()
            .skip(1)
            .for_each(|width| *width += size);
    }

    /// Reads the metrics and the parameters of a font. Returns `None` for a
    /// file that is not a correct TFM file.
    pub(crate) fn read(
        bytes: &[u8],
        size: FontSize,
        meter: &Meter,
    ) -> Result<Option<(Metrics, MeteredVec<Scaled>)>, Halt> {
        let mut metrics = Metrics::empty(meter);
        let mut dimens = MeteredVec::new(meter);
        let complete = metrics.fill(bytes, size, &mut dimens)?;
        Ok(complete.map(|()| (metrics, dimens)))
    }

    /// Returns `None` for an incorrect file.
    fn fill(
        &mut self,
        bytes: &[u8],
        size: FontSize,
        dimens: &mut MeteredVec<Scaled>,
    ) -> Result<Option<()>, Halt> {
        macro_rules! require {
            ($value:expr) => {
                match $value {
                    Some(value) => value,
                    None => return Ok(None),
                }
            };
        }
        let (counts, _) = require!(bytes.split_at_checked(24));
        let mut halves = [0_usize; 12];
        for (half, pair) in halves.iter_mut().zip(counts.as_chunks().0) {
            *half = usize::from(u16::from_be_bytes(*pair));
        }
        let [
            length,
            header,
            first,
            last,
            widths,
            heights,
            depths,
            italics,
            program,
            kerns,
            recipes,
            params,
        ] = halves;
        require!((first <= last + 1 && last <= 255).then_some(()));
        let count = last + 1 - first;
        let sections = [
            header, count, widths, heights, depths, italics, program, kerns, recipes, params,
        ];
        let known = [widths, heights, depths, italics];
        let correct = halves.iter().all(|half| *half < 1 << 15)
            && header >= 2
            && !known.contains(&0)
            && length == 6 + sections.iter().sum::<usize>();
        require!(correct.then_some(()));
        let body = require!(bytes.get(24..4 * length));
        let mut reader = Reader {
            words: body.as_chunks().0.iter(),
        };
        reader.word();
        let design = i32::from_be_bytes(require!(reader.word())) >> 4;
        require!((design >= 1 << 16).then_some(()));
        self.design_size = Scaled(design);
        self.size = match size {
            FontSize::At(size) => size,
            FontSize::Scaled(scale) => self.design_size.ratio(scale, 1000),
        };
        require!((1..MAX_FONT_SIZE).contains(&self.size.0).then_some(()));
        let scale = Scale::new(self.size);
        (2..header).for_each(|_| {
            reader.word();
        });
        self.first = first;
        self.chars.reserve(count)?;
        for _ in 0..count {
            let [width, sizes, shape, rest] = require!(reader.word());
            let row = CharRow {
                width,
                height: sizes >> 4,
                depth: sizes & 15,
                italic: shape >> 2,
                tag: match shape & 3 {
                    0 => Tag::None,
                    1 => Tag::Program(rest),
                    2 => Tag::Larger(rest),
                    _ => Tag::Extensible(rest),
                },
            };
            let limit = match row.tag {
                Tag::Program(start) => usize::from(start) < program,
                Tag::Extensible(recipe) => usize::from(recipe) < recipes,
                Tag::None | Tag::Larger(_) => true,
            };
            let correct = usize::from(row.width) < widths
                && usize::from(row.height) < heights
                && usize::from(row.depth) < depths
                && usize::from(row.italic) < italics
                && limit;
            require!(correct.then_some(()));
            self.chars.push(row)?;
        }
        require!(self.has_correct_larger_characters().then_some(()));
        for (table, count) in [
            (&mut self.widths, widths),
            (&mut self.heights, heights),
            (&mut self.depths, depths),
            (&mut self.italics, italics),
        ] {
            table.reserve(count)?;
            for _ in 0..count {
                table.push(require!(scale.apply(require!(reader.word()))))?;
            }
            require!((table[0] == Scaled::ZERO).then_some(()));
        }
        self.program.reserve(program)?;
        for index in 0..program {
            let command = require!(reader.word());
            let [skip, next, op, rest] = command;
            let jump = usize::from(op) << 8 | usize::from(rest);
            let correct = if skip > STOP {
                if skip == 255 && index == 0 {
                    self.boundary = Some(next);
                }
                if skip == 255 && index + 1 == program {
                    self.left_program = Some(jump);
                }
                jump < program
            } else {
                (self.boundary == Some(next) || self.exists(next))
                    && (skip == STOP || index + usize::from(skip) + 1 < program)
                    && match op.checked_sub(KERN) {
                        None => self.exists(rest),
                        Some(high) => (usize::from(high) << 8 | usize::from(rest)) < kerns,
                    }
            };
            require!(correct.then_some(()));
            self.program.push(command)?;
        }
        self.kerns.reserve(kerns)?;
        for _ in 0..kerns {
            self.kerns
                .push(require!(scale.apply(require!(reader.word()))))?;
        }
        self.recipes.reserve(recipes)?;
        for _ in 0..recipes {
            let [top, middle, bottom, repeated] = require!(reader.word());
            let part = |code: u8| (code != 0).then_some(code);
            let recipe = Recipe {
                top: part(top),
                middle: part(middle),
                bottom: part(bottom),
                repeated,
            };
            let parts = [recipe.top, recipe.middle, recipe.bottom, Some(repeated)];
            let correct = parts.into_iter().flatten().all(|code| self.exists(code));
            require!(correct.then_some(()));
            self.recipes.push(recipe)?;
        }
        dimens.reserve(params.max(MIN_DIMENS))?;
        for index in 0..params {
            let word = require!(reader.word());
            dimens.push(if index == 0 {
                // The slant is a ratio, so the size does not change it.
                Scaled(i32::from_be_bytes(word) >> 4)
            } else {
                require!(scale.apply(word))
            })?;
        }
        dimens.grow_to(MIN_DIMENS, || Scaled::ZERO)?;
        self.false_boundary = self.boundary.filter(|code| !self.exists(*code));
        Ok(Some(()))
    }

    /// Each next larger character must exist, and no character comes again.
    fn has_correct_larger_characters(&self) -> bool {
        (0..self.chars.len()).all(|start| {
            let mut index = start;
            (0..=self.chars.len()).any(|_| match self.chars[index].tag {
                Tag::Larger(code) => match self.index(code) {
                    Some(next) => {
                        index = next;
                        false
                    }
                    None => false,
                },
                _ => true,
            })
        })
    }

    fn index(&self, code: u8) -> Option<usize> {
        let index = usize::from(code).checked_sub(self.first)?;
        (self.chars.get(index)?.width != 0).then_some(index)
    }

    pub(crate) fn exists(&self, code: u8) -> bool {
        self.index(code).is_some()
    }

    pub(crate) fn char(&self, code: u8) -> Option<CharInfo> {
        let row = self.chars[self.index(code)?];
        Some(CharInfo {
            width: self.widths[usize::from(row.width)],
            height: self.heights[usize::from(row.height)],
            depth: self.depths[usize::from(row.depth)],
            italic: self.italics[usize::from(row.italic)],
            tag: row.tag,
        })
    }

    pub(crate) fn recipe(&self, index: u8) -> Option<Recipe> {
        self.recipes.get(usize::from(index)).copied()
    }

    /// The first command for a character, or for the left boundary of a word
    /// when `left` is `None`.
    pub(crate) fn program_of(&self, left: Option<u8>) -> Option<usize> {
        let Some(left) = left else {
            return self.left_program;
        };
        let Tag::Program(start) = self.char(left)?.tag else {
            return None;
        };
        let start = usize::from(start);
        let [skip, _, high, low] = *self.program.get(start)?;
        // The start of a program after the first 256 commands is a jump.
        Some(match skip > STOP {
            true => usize::from(high) << 8 | usize::from(low),
            false => start,
        })
    }

    /// Finds the command for `right` and tells how many commands it read.
    pub(crate) fn pair(&self, left: Option<u8>, right: u8) -> (Option<Pair>, usize) {
        let mut read = 0;
        let mut at = self.program_of(left);
        while let Some(index) = at
            && let Some([skip, next, op, rest]) = self.program.get(index).copied()
        {
            read += 1;
            if next == right && skip <= STOP {
                return (self.command(op, rest), read);
            }
            at = (skip < STOP).then_some(index + usize::from(skip) + 1);
        }
        (None, read)
    }

    fn command(&self, op: u8, rest: u8) -> Option<Pair> {
        if let Some(high) = op.checked_sub(KERN) {
            let index = usize::from(high) << 8 | usize::from(rest);
            return self.kerns.get(index).copied().map(Pair::Kern);
        }
        Some(Pair::Ligature(LigatureOp {
            code: rest,
            keeps_left: op & 2 != 0,
            keeps_right: op & 1 != 0,
            moves: op >> 2,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::Limit;

    #[test]
    fn a_size_has_the_rounding_of_tex() {
        let ten = Scale::new(Scaled(10 << 16));
        assert_eq!(ten.apply([0, 16, 0, 0]), Some(Scaled(10 << 16)));
        assert_eq!(ten.apply([255, 240, 0, 0]), Some(Scaled(-(10 << 16))));
        assert_eq!(ten.apply([0, 5, 85, 85]), Some(Scaled(218_453)));
        assert_eq!(ten.apply([1, 0, 0, 0]), None);
        let large = Scale::new(Scaled(1000 << 16));
        assert_eq!(large.apply([0, 16, 0, 0]), Some(Scaled(1000 << 16)));
    }

    #[test]
    fn no_file_is_too_short_to_read() {
        let meter = Meter::new(1 << 20, Limit::LiveBytes);
        for length in 0..64 {
            let read = Metrics::read(&vec![0; length], FontSize::Scaled(1000), &meter);
            assert!(matches!(read, Ok(None)), "{length}");
        }
        assert_eq!(meter.used(), 0);
    }
}
