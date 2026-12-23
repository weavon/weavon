//! Plain text: Latin letters, digits and common punctuation.
//!
//! The shaper gives each plain character its own glyph. Only the kerning of a
//! glyph depends on the next character. So one table for each font gives the
//! same widths and the same glyph runs as the shaper.

use super::*;
use crate::display::{Drawn, Turn};

const SLOTS: usize = LATIN_SLOTS + 0x17;
const LATIN_SLOTS: usize = 0x160;
const PAIRS: usize = 1 << PAIR_BITS;
const PAIR_BITS: u32 = 11;
const MAX_PLAIN_FONTS: usize = 32;

/// The place of `c` in a table, or `None` when `c` is not plain. U+00AD draws
/// nothing, and an emoji face can have U+00A9 and U+00AE.
#[inline(always)]
fn slot(c: char) -> Option<usize> {
    let cp = c as usize;
    match cp {
        0x20..=0x7E | 0xA0..=0xA8 | 0xAA..=0xAC | 0xAF..=0x17F => Some(cp - 0x20),
        0x2010..=0x2026 => Some(cp - 0x2010 + LATIN_SLOTS),
        _ => None,
    }
}

#[inline(always)]
fn next_char(text: &str, at: &mut usize) -> Option<char> {
    let byte = *text.as_bytes().get(*at)?;
    let c = if byte.is_ascii() {
        char::from(byte)
    } else {
        text.get(*at..)?.chars().next()?
    };
    *at += c.len_utf8();
    Some(c)
}

#[derive(Clone, Copy, Default)]
struct Slots([u64; SLOTS.div_ceil(u64::BITS as usize)]);

impl Slots {
    fn insert(&mut self, slot: usize) {
        if let Some(bits) = self.0.get_mut(slot / 64) {
            *bits |= 1 << (slot % 64);
        }
    }

    #[inline(always)]
    fn contains(&self, slot: usize) -> bool {
        (self.0.get(slot / 64)).is_some_and(|bits| bits >> (slot % 64) & 1 == 1)
    }

    fn contains_all(&self, other: &Self) -> bool {
        (self.0.iter().zip(&other.0)).all(|(have, need)| need & !have == 0)
    }
}

#[derive(Clone)]
pub(crate) struct WrittenText {
    face: usize,
    used: Slots,
    glyphs: Arc<Drawn>,
}

#[derive(Clone, Copy)]
enum Cell {
    Unknown,
    NeedsShaper,
    Plain(PlainGlyph),
}

#[derive(Clone, Copy)]
struct PlainGlyph {
    face: u32,
    glyph: u16,
    /// The advance at size 1.
    advance: f64,
}

#[derive(Clone, Copy)]
struct Pair {
    key: u64,
    /// The kerning in 1/1000 em, as the `TJ` operator takes it.
    adjust: i32,
    /// The kerning at size 1.
    kern: f64,
}

#[derive(Clone)]
pub(super) struct PlainFont {
    font: Font,
    cells: Box<[Cell; SLOTS]>,
    pairs: Box<[Pair; PAIRS]>,
    recorded: Slots,
}

impl PlainFont {
    fn new(font: Font) -> Self {
        let empty = Pair {
            key: 0,
            adjust: 0,
            kern: 0.0,
        };
        Self {
            font,
            cells: Box::new([Cell::Unknown; SLOTS]),
            pairs: Box::new([empty; PAIRS]),
            recorded: Slots::default(),
        }
    }

    pub(super) fn clear_usage(&mut self) {
        self.recorded = Slots::default();
    }
}

impl Fonts {
    #[inline(always)]
    fn plain_font(&mut self, font: Font) -> usize {
        let last = self.last_plain;
        if self.plain.get(last).is_some_and(|known| known.font == font) {
            return last;
        }
        self.last_plain = self.find_plain_font(font);
        self.last_plain
    }

    fn find_plain_font(&mut self, font: Font) -> usize {
        if let Some(index) = self.plain.iter().position(|known| known.font == font) {
            return index;
        }
        if self.plain.len() >= MAX_PLAIN_FONTS {
            self.plain.clear();
        }
        self.plain.push(PlainFont::new(font));
        self.plain.len() - 1
    }

    #[inline(always)]
    fn plain_glyph(&mut self, index: usize, c: char) -> Option<PlainGlyph> {
        let slot = slot(c)?;
        match self.plain.get(index)?.cells.get(slot)? {
            Cell::Plain(glyph) => Some(*glyph),
            Cell::NeedsShaper => None,
            Cell::Unknown => self.learn_glyph(index, slot, c),
        }
    }

    #[cold]
    fn learn_glyph(&mut self, index: usize, slot: usize, c: char) -> Option<PlainGlyph> {
        let font = self.plain.get(index)?.font;
        let mut buf = [0; 4];
        let (placed, missing, _) = self.place(c.encode_utf8(&mut buf), font, Direction::Ltr);
        let plain = match placed.as_slice() {
            [glyph] if missing.is_empty() && !glyph.substitute && glyph.glyph != 0 => self
                .faces
                .get(glyph.face)
                .filter(|face| !face.pictures.has_pictures())
                .and_then(|_| u32::try_from(glyph.face).ok())
                .map(|face| PlainGlyph {
                    face,
                    glyph: glyph.glyph,
                    advance: glyph.advance,
                }),
            _ => None,
        };
        *self.plain.get_mut(index)?.cells.get_mut(slot)? =
            plain.map_or(Cell::NeedsShaper, Cell::Plain);
        plain
    }

    #[inline(always)]
    fn plain_pair(&mut self, index: usize, a: PlainGlyph, b: PlainGlyph) -> Pair {
        let glyphs = u32::from(a.glyph) << 16 | u32::from(b.glyph);
        let place = (glyphs.wrapping_mul(0x9E37_79B9) >> (32 - PAIR_BITS)) as usize;
        let key = u64::from(a.face) << 32 | u64::from(glyphs);
        let known = (self.plain.get(index)).and_then(|font| font.pairs.get(place));
        match known {
            Some(pair) if pair.key == key && a.face == b.face => *pair,
            _ => self.learn_pair(index, place, key, a, b),
        }
    }

    #[cold]
    fn learn_pair(
        &mut self,
        index: usize,
        place: usize,
        key: u64,
        a: PlainGlyph,
        b: PlainGlyph,
    ) -> Pair {
        let mut pair = Pair {
            key,
            adjust: 0,
            kern: 0.0,
        };
        if a.face != b.face {
            return pair;
        }
        if let Some(entry) = self.faces.get(a.face as usize) {
            let data = entry.data.face();
            let raw = f64::from(data.kern(GlyphId(a.glyph), GlyphId(b.glyph)))
                / f64::from(data.units_per_em().max(1));
            pair.adjust = -((raw * 1000.0).round() as i32);
            pair.kern = if entry.scale == 1.0 {
                raw
            } else {
                raw * entry.scale
            };
        }
        if let Some(known) = (self.plain.get_mut(index)).and_then(|font| font.pairs.get_mut(place))
        {
            *known = pair;
        }
        pair
    }

    /// Returns the width of a plain text at size 1, or `None` when the text
    /// needs the shaper. The call records no glyph use.
    #[inline]
    pub(super) fn plain_width(&mut self, text: &str, font: Font) -> Option<f64> {
        let index = self.plain_font(font);
        let mut at = 0;
        let mut glyph = self.plain_glyph(index, next_char(text, &mut at)?)?;
        let mut width = 0.0;
        while let Some(c) = next_char(text, &mut at) {
            let next = self.plain_glyph(index, c)?;
            width += glyph.advance + self.plain_pair(index, glyph, next).kern;
            glyph = next;
        }
        Some(width + glyph.advance)
    }

    /// Records the glyphs of a plain text and adds them to `glyphs` and
    /// `gaps`. Returns the font resource, or `None` when the text needs the
    /// shaper or more than one font resource.
    pub(crate) fn push_plain(
        &mut self,
        text: &str,
        font: Font,
        glyphs: &mut Vec<u16>,
        gaps: &mut Vec<Gap>,
    ) -> Option<usize> {
        let index = self.plain_font(font);
        let mut at = 0;
        let mut glyph = self.drawn_glyph(index, next_char(text, &mut at)?)?;
        let face = glyph.face;
        glyphs.push(glyph.glyph);
        while let Some(c) = next_char(text, &mut at) {
            let next = self.drawn_glyph(index, c)?;
            if next.face != face {
                return None;
            }
            let adjust = self.plain_pair(index, glyph, next).adjust;
            if adjust != 0 {
                gaps.push(Gap {
                    glyphs_before: glyphs.len(),
                    adjust,
                });
            }
            glyphs.push(next.glyph);
            glyph = next;
        }
        Some(self.variant(face as usize, font))
    }

    #[inline(always)]
    fn drawn_glyph(&mut self, index: usize, c: char) -> Option<PlainGlyph> {
        let glyph = self.plain_glyph(index, c)?;
        let slot = slot(c)?;
        if !self.plain.get(index)?.recorded.contains(slot) {
            self.record_plain(index, slot, c, glyph)?;
        }
        Some(glyph)
    }

    #[cold]
    fn record_plain(
        &mut self,
        index: usize,
        slot: usize,
        c: char,
        glyph: PlainGlyph,
    ) -> Option<()> {
        let face = self.faces.get_mut(glyph.face as usize)?;
        if !face.maps_to(GlyphId(glyph.glyph), &[c]) {
            return None;
        }
        self.plain.get_mut(index)?.recorded.insert(slot);
        Some(())
    }

    pub(crate) fn plain_object(
        &mut self,
        text: &str,
        font: Font,
        size: f64,
        color: Rgb,
        at: (f64, f64),
        stretch: f64,
    ) -> Option<TextObject> {
        let (mut glyphs, mut gaps) = (Vec::with_capacity(text.len()), Vec::new());
        let variant = self.push_plain(text, font, &mut glyphs, &mut gaps)?;
        let mut object = self.empty_object(variant, size, color, at, stretch)?;
        if let Some(run) = object.runs.first_mut() {
            (run.glyphs, run.gaps) = (glyphs, gaps);
        }
        Some(object)
    }

    pub(crate) fn write_plain<'t>(
        &self,
        object: &TextObject,
        texts: impl Iterator<Item = &'t str>,
        write: fn(&mut Drawn, &TextRun),
    ) -> Option<WrittenText> {
        let [run] = object.runs.as_slice() else {
            return None;
        };
        let mut used = Slots::default();
        for c in texts.flat_map(str::chars) {
            used.insert(slot(c)?);
        }
        let mut glyphs = Drawn::default();
        write(&mut glyphs, run);
        Some(WrittenText {
            face: (self.variants.iter())
                .find(|known| known.id == run.font)?
                .face,
            used,
            glyphs: Arc::new(glyphs),
        })
    }

    /// The text object of a text that a worker wrote. Returns `None` when the
    /// document does not have the use of each glyph yet, because the order of
    /// the document sets that record.
    pub(crate) fn written_object(
        &mut self,
        text: &WrittenText,
        font: Font,
        size: f64,
        color: Rgb,
        at: (f64, f64),
    ) -> Option<TextObject> {
        let index = self.plain_font(font);
        if self.outlined || !self.plain.get(index)?.recorded.contains_all(&text.used) {
            return None;
        }
        let variant = self.variant(text.face, font);
        let mut object = self.empty_object(variant, size, color, at, 1.0)?;
        object.runs.first_mut()?.written = Some(Arc::clone(&text.glyphs));
        Some(object)
    }

    fn empty_object(
        &self,
        variant: usize,
        size: f64,
        color: Rgb,
        at: (f64, f64),
        stretch: f64,
    ) -> Option<TextObject> {
        let variant = self.variants.get(variant)?;
        let scale = self.faces.get(variant.face)?.scale;
        Some(TextObject {
            color,
            bold_width: variant.bold.then(|| (size * 0.03).max(0.1)),
            origin: Some(Origin {
                at: at.into(),
                turn: Turn::Inline,
                skew: if variant.italic {
                    OBLIQUE * stretch
                } else {
                    0.0
                },
                block_scale: stretch,
            }),
            actual: None,
            runs: vec![TextRun {
                font: variant.id,
                size: size * scale,
                bold: variant.bold,
                origin: None,
                letter_spacing: None,
                rise: 0.0,
                text: RunText::Glyphs,
                glyphs: Vec::new(),
                gaps: Vec::new(),
                written: None,
            }],
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FONTS: [Font; 5] = [
        Font::REGULAR,
        Font::BOLD,
        Font::OBLIQUE,
        Font::BOLD_OBLIQUE,
        Font::MONO,
    ];

    fn check(plain: &mut Fonts, shaped: &mut Fonts, text: &str, font: Font) {
        let place = format!("{text:?} in {font:?}");
        let width = plain.plain_width(text, font);
        assert_eq!(width, Some(shaped.extent(text, font).width), "{place}");
        let object = plain.plain_object(text, font, 10.0, [0.0; 3], (1.0, 2.0), 1.0);
        let [run] = &object.expect(&place).runs[..] else {
            panic!("{place} has more than one run");
        };
        let runs = shaped.runs_with_cjk_pref(text, font, Direction::Ltr, false);
        let [expected] = &runs[..] else {
            panic!("the shaper gives {} runs for {place}", runs.len());
        };
        assert_eq!(run.text, expected.text, "{place}");
        assert_eq!(run.font, shaped.variants[expected.variant].id, "{place}");
        assert!(
            (run.glyphs.iter()).eq(expected.glyphs.iter().map(|(glyph, _)| glyph)),
            "{place}"
        );
        let gaps = (expected.glyphs.iter().zip(1..))
            .filter(|((_, adjust), _)| *adjust != 0)
            .map(|((_, adjust), before)| (before, *adjust));
        assert!(
            (run.gaps.iter().map(|gap| (gap.glyphs_before, gap.adjust))).eq(gaps),
            "{place}"
        );
        let used = |fonts: &Fonts| -> Vec<_> {
            (fonts.faces.iter())
                .map(|face| {
                    (face.used.iter())
                        .map(|(glyph, text)| (*glyph, text.to_vec()))
                        .collect::<Vec<_>>()
                })
                .collect()
        };
        assert_eq!(used(plain), used(shaped), "{place}");
    }

    #[test]
    fn a_plain_text_has_the_widths_and_the_glyphs_of_the_shaper() {
        let mut plain = Fonts::core().unwrap();
        let mut shaped = Fonts::core().unwrap();
        for _ in 0..2 {
            for font in FONTS {
                for text in [
                    "A",
                    "AVATAR To Wa. LT Yes",
                    "\u{201C}Caf\u{E9}\u{201D} \u{2013} 1,234.56 (a/b) \u{2026}",
                    "Stra\u{DF}e \u{141}\u{F3}d\u{17A} \u{D8}re",
                    " a  b ",
                ] {
                    check(&mut plain, &mut shaped, text, font);
                }
            }
            plain.clear_pass_usage();
            shaped.clear_pass_usage();
        }
    }

    #[test]
    fn a_pair_keeps_its_kerning_when_other_pairs_take_its_place() {
        let mut plain = Fonts::core().unwrap();
        let shaped = Fonts::core().unwrap();
        let letters = ('A'..='Z').chain('a'..='z').chain(".,-'".chars());
        let pairs: Vec<String> = (letters.clone())
            .flat_map(|a| letters.clone().map(move |b| format!("{a}{b}")))
            .collect();
        assert!(pairs.len() > PAIRS);
        for _ in 0..2 {
            for pair in &pairs {
                let width = plain.plain_width(pair, Font::REGULAR);
                let expected = shaped.extent(pair, Font::REGULAR).width;
                assert_eq!(width, Some(expected), "{pair}");
            }
        }
    }

    #[test]
    fn a_text_that_needs_the_shaper_is_not_plain() {
        let mut fonts = Fonts::core().unwrap();
        for text in [
            "",
            "e\u{301}",
            "a\u{AD}b",
            "\u{5D0}",
            "\u{645}\u{631}",
            "\u{4E2D}",
            "\u{1F600}",
            "a\u{200D}b",
        ] {
            assert_eq!(fonts.plain_width(text, Font::REGULAR), None, "{text:?}");
        }
    }

    #[test]
    fn a_document_can_use_more_fonts_than_there_are_tables() {
        let mut fonts = Fonts::core().unwrap();
        let expected = fonts.plain_width("Text", Font::BOLD);
        for cjk in 1..=2 * MAX_PLAIN_FONTS as u16 {
            let font = Font {
                cjk,
                ..Font::REGULAR
            };
            assert!(fonts.plain_width("Text", font).is_some());
            assert!(fonts.plain.len() <= MAX_PLAIN_FONTS);
        }
        assert_eq!(fonts.plain_width("Text", Font::BOLD), expected);
    }
}
