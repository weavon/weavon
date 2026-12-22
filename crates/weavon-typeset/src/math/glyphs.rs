//! The glyphs of the math face, and its taller and wider forms.

use weavon_ast::slicing::SliceExt as _;
use weavon_font::{GlyphId, MathAssembly, MathPart, MathStretch};

use super::open_type::{Engine, Ink, MathBox};

/// The most parts that one assembled symbol can have.
const MAX_PARTS: usize = 512;

/// The length that a stretched symbol needs, in em.
#[derive(Clone, Copy)]
pub(super) enum Target {
    /// The smallest glyph with this length, or parts that have it.
    AtLeast(f64),
    /// The smallest glyph with this length, or the largest glyph.
    Glyph(f64),
    /// The largest glyph that is not longer.
    AtMost(f64),
}

impl Engine<'_> {
    pub(super) fn glyph(&self, glyph: GlyphId, text: char, size: f64) -> MathBox {
        let unit = size / self.units_per_em;
        let (ascent, descent) = self.face.ink_box(glyph).map_or((0.0, 0.0), |bbox| {
            (f64::from(bbox.y_max) * unit, -f64::from(bbox.y_min) * unit)
        });
        let glyphs = vec![(glyph, text)];
        MathBox {
            width: f64::from(self.face.advance(glyph)) * unit,
            ascent,
            descent,
            italics: self
                .table
                .italics_correction(glyph)
                .map_or(0.0, |value| f64::from(value) * unit),
            ..MathBox::one(0.0, 0.0, Ink::Glyphs { size, glyphs })
        }
    }

    /// Lays out `symbol` with the taller or wider forms of the math face. The
    /// box keeps the position of the ink. Returns `None` when the face does
    /// not have the symbol.
    pub(super) fn stretched(
        &self,
        symbol: char,
        stretch: MathStretch,
        target: Target,
        size: f64,
    ) -> Option<MathBox> {
        let base = self.face.glyph(symbol)?;
        let units = |length: f64| length / size * self.units_per_em;
        let mut best = base;
        let Some(construction) = self.table.construction(base, stretch) else {
            return Some(self.glyph(base, symbol, size));
        };
        let known = |glyph: GlyphId| glyph.0 < self.face.num_glyphs();
        let variants = construction.variants().filter(|v| known(v.glyph));
        let (least, assemble) = match target {
            Target::AtLeast(length) => (units(length), true),
            Target::Glyph(length) => (units(length), false),
            Target::AtMost(length) => {
                if let Some(widest) = variants
                    .take_while(|v| f64::from(v.advance) <= units(length))
                    .last()
                {
                    best = widest.glyph;
                }
                return Some(self.glyph(best, symbol, size));
            }
        };
        for variant in variants {
            best = variant.glyph;
            if f64::from(variant.advance) >= least {
                return Some(self.glyph(best, symbol, size));
            }
        }
        let parts = construction
            .assembly()
            .filter(|_| assemble)
            .and_then(|assembly| {
                let parts: Vec<_> = assembly.parts().filter(|part| known(part.glyph)).collect();
                let placed = self.assemble(&parts, least)?;
                Some(self.assembled(symbol, &placed, assembly, stretch, size))
            });
        Some(parts.unwrap_or_else(|| self.glyph(best, symbol, size)))
    }

    /// Returns the glyphs of an assembly that is at least `target` font units
    /// long, each with its start, and the full length. The extenders repeat
    /// the smallest number of times, and the overlap then takes the rest.
    fn assemble(&self, parts: &[MathPart], target: f64) -> Option<(Vec<(f64, GlyphId)>, f64)> {
        let least_overlap = f64::from(self.table.min_connector_overlap());
        let sum = |extenders: bool| {
            let of_kind = parts
                .iter()
                .filter(move |part| part.is_extender == extenders);
            of_kind.fold((0.0, 0.0), |(count, length), part| {
                (count + 1.0, length + f64::from(part.full_advance))
            })
        };
        let ((fixed, fixed_length), (extenders, extender_length)) = (sum(false), sum(true));
        let length = |repeats: f64, overlap: f64| {
            fixed_length + repeats * extender_length
                - overlap * (fixed + repeats * extenders - 1.0).max(0.0)
        };
        let gain = extender_length - least_overlap * extenders;
        let missing = target - length(0.0, least_overlap);
        let repeats = if missing <= 0.0 {
            0.0
        } else if gain > 0.0 {
            (missing / gain).ceil()
        } else {
            return None;
        };
        let joints = fixed + repeats * extenders - 1.0;
        if joints < 0.0 || joints >= MAX_PARTS as f64 {
            return None;
        }

        let mut sequence: Vec<&MathPart> = Vec::new();
        for part in parts {
            let times = if part.is_extender {
                repeats as usize
            } else {
                1
            };
            sequence.extend(std::iter::repeat_n(part, times));
        }
        let mut overlap = if joints > 0.0 {
            (length(repeats, 0.0) - target) / joints
        } else {
            0.0
        };
        for index in 1..sequence.len() {
            let (before, after) = (sequence.copy_at(index - 1), sequence.copy_at(index));
            overlap = overlap
                .min(f64::from(before.end_connector))
                .min(f64::from(after.start_connector));
        }
        let overlap = overlap.max(least_overlap);

        let mut start = 0.0;
        let mut end = 0.0;
        let placed = sequence
            .into_iter()
            .map(|part| {
                let at = start;
                end = at + f64::from(part.full_advance);
                start = end - overlap;
                (at, part.glyph)
            })
            .collect();
        Some((placed, end))
    }

    fn assembled(
        &self,
        symbol: char,
        (placed, length): &(Vec<(f64, GlyphId)>, f64),
        assembly: MathAssembly<'_>,
        stretch: MathStretch,
        size: f64,
    ) -> MathBox {
        let unit = size / self.units_per_em;
        let vertical = stretch == MathStretch::Vertical;
        let mut out = MathBox {
            ascent: f64::NEG_INFINITY,
            descent: f64::NEG_INFINITY,
            italics: f64::from(assembly.italics_correction()) * unit,
            ..MathBox::default()
        };
        let mut parts = Vec::with_capacity(placed.len());
        for &(start, glyph) in placed {
            let Some(bbox) = self.face.ink_box(glyph) else {
                continue;
            };
            let at = if vertical {
                (0.0, (start - f64::from(bbox.y_min)) * unit)
            } else {
                ((start - f64::from(bbox.x_min)) * unit, 0.0)
            };
            parts.push((at.0, at.1, glyph));
            if vertical {
                out.width = out.width.max(f64::from(self.face.advance(glyph)) * unit);
            } else {
                out.ascent = out.ascent.max(f64::from(bbox.y_max) * unit);
                out.descent = out.descent.max(-f64::from(bbox.y_min) * unit);
            }
        }
        if vertical || parts.is_empty() {
            (out.ascent, out.descent) = (if vertical { length * unit } else { 0.0 }, 0.0);
        }
        if !vertical {
            out.width = length * unit;
        }
        out.items = MathBox::one(
            0.0,
            0.0,
            Ink::Assembly {
                size,
                symbol,
                parts,
            },
        )
        .items;
        out
    }
}
