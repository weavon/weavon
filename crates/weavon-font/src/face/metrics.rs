use super::cmap::cmap_lookup;
use super::{Face, GlyphId, VMetrics};
use crate::otl;
use crate::reader::{binary_search, i16_at, u16_at, u32_at};

impl<'a> Face<'a> {
    /// Returns the real measured x-height from `OS/2.sxHeight` or the `'x'`
    /// glyph bounding box, or `None` when the face provides neither.
    pub fn measured_x_height(&self) -> Option<i16> {
        let os2 = self.opt_table(self.idx.os2);
        let version = u16_at(os2, 0).unwrap_or(0);
        if version >= 2
            && let Some(xh) = i16_at(os2, 86).filter(|v| *v > 0)
        {
            return Some(xh);
        }
        self.glyph('x')
            .and_then(|g| self.bbox(g))
            .map(|r| r.y_max)
            .filter(|v| *v > 0)
    }

    /// Returns the measured ideographic glyph height (`y_max - y_min`) for CJK
    /// faces from representative ideographs/syllables, or `None` when no CJK
    /// glyph bounding box is available.
    pub fn measured_ideographic_height(&self) -> Option<i16> {
        for sample in ['\u{6C34}', '\u{4E2D}', '\u{D55C}', '\u{3042}'] {
            if let Some(g) = self.glyph(sample)
                && let Some(rect) = self.bbox(g)
            {
                let h = rect.y_max.saturating_sub(rect.y_min);
                if h > 0 {
                    return Some(h);
                }
            }
        }
        None
    }

    /// Returns the glyph that the `cmap` table maps `c` to.
    pub fn glyph(&self, c: char) -> Option<GlyphId> {
        let sub = self.idx.cmap?;
        let data = self.table(sub.span);
        let code = u32::from(c);
        let mut g = cmap_lookup(data, sub.format, code);
        if sub.symbol && g.is_none() && code <= 0xFF {
            g = cmap_lookup(data, sub.format, 0xF000 + code);
        }
        match g {
            Some(g) if g != 0 && g < self.idx.num_glyphs => Some(GlyphId(g)),
            _ => None,
        }
    }

    /// Returns the advance width of a glyph, or 0 for an unknown glyph.
    pub fn advance(&self, g: GlyphId) -> u16 {
        if g.0 >= self.idx.num_glyphs {
            return 0;
        }
        let hmtx = self.table(self.idx.hmtx);
        let i = usize::from(g.0.min(self.idx.num_h_metrics - 1));
        u16_at(hmtx, 4 * i).unwrap_or(0)
    }

    /// Returns the left side bearing of a glyph, or 0 for an unknown glyph.
    pub fn lsb(&self, g: GlyphId) -> i16 {
        if g.0 >= self.idx.num_glyphs {
            return 0;
        }
        let hmtx = self.table(self.idx.hmtx);
        let nhm = self.idx.num_h_metrics;
        let pos = if g.0 < nhm {
            4 * usize::from(g.0) + 2
        } else {
            4 * usize::from(nhm) + 2 * usize::from(g.0 - nhm)
        };
        i16_at(hmtx, pos).unwrap_or(0)
    }

    /// Returns `true` when the face contains either a `GPOS` or `kern` table.
    pub fn has_kerning(&self) -> bool {
        self.idx.gpos.is_some() || self.idx.kern.is_some()
    }

    /// Returns `(x_placement, x_advance)` in font units from OpenType `GPOS`
    /// `halt` (alternate half-widths), falling back to `palt` (proportional
    /// alternate widths), when the face defines either feature for `g`.
    pub fn punct_halfwidth_adjust(&self, g: GlyphId) -> Option<(i16, i16)> {
        let gpos = self.opt_table(self.idx.gpos);
        if gpos.is_empty() {
            return None;
        }
        let halt = otl::feature_lookups(gpos, *b"halt");
        if !halt.is_empty()
            && let Some(v) = otl::single_pos(gpos, &halt, g.0)
        {
            return Some(v);
        }
        let palt = otl::feature_lookups(gpos, *b"palt");
        if !palt.is_empty() {
            return otl::single_pos(gpos, &palt, g.0);
        }
        None
    }

    /// Returns the horizontal x-advance adjustment in font units from the
    /// OpenType `GPOS` `chws` (contextual half-width spacing) feature for pair
    /// `(a, b)`, when the face defines `chws` for that pair.
    pub fn chws_adjust(&self, a: GlyphId, b: GlyphId) -> Option<i16> {
        let gpos = self.opt_table(self.idx.gpos);
        if gpos.is_empty() {
            return None;
        }
        let lookups = otl::feature_lookups(gpos, *b"chws");
        if lookups.is_empty() {
            return None;
        }
        otl::pair_adjust(gpos, &lookups, a.0, b.0)
    }

    /// Returns the horizontal kerning between two glyphs in font units.
    ///
    /// The value comes from the `GPOS` `kern` feature (pair adjustment), or
    /// from the `kern` table when `GPOS` has no value for the pair.
    pub fn kern(&self, a: GlyphId, b: GlyphId) -> i16 {
        let gpos = self.opt_table(self.idx.gpos);
        if !gpos.is_empty() {
            let lookups = otl::feature_lookups(gpos, *b"kern");
            if let Some(v) = otl::pair_adjust(gpos, &lookups, a.0, b.0) {
                return v;
            }
        }
        self.kern_table(a, b)
    }

    /// Returns the kerning from the `kern` table (format 0 subtables).
    pub(crate) fn kern_table(&self, a: GlyphId, b: GlyphId) -> i16 {
        let kern = self.opt_table(self.idx.kern);
        if u16_at(kern, 0) != Some(0) {
            return 0;
        }
        let n = usize::from(u16_at(kern, 2).unwrap_or(0));
        let key = (u32::from(a.0) << 16) | u32::from(b.0);
        let mut pos = 4usize;
        let mut total = 0i16;
        for _ in 0..n {
            let (Some(len), Some(cov)) = (u16_at(kern, pos + 2), u16_at(kern, pos + 4)) else {
                break;
            };
            // Format 0, horizontal, not minimum values, not cross-stream.
            if cov >> 8 == 0 && cov & 0x07 == 0x01 {
                let pairs = usize::from(u16_at(kern, pos + 6).unwrap_or(0));
                let found = binary_search(kern, pos + 14, pairs, 6, |o| {
                    Some(u32_at(kern, o)?.cmp(&key))
                });
                if let Some(o) = found {
                    total = total.saturating_add(i16_at(kern, o + 4).unwrap_or(0));
                }
            }
            pos += usize::from(len).max(6);
        }
        total
    }

    /// Returns the vertical metrics of the font.
    pub fn metrics(&self) -> VMetrics {
        let hhea = self.table(self.idx.hhea);
        let os2 = self.opt_table(self.idx.os2);
        let post = self.opt_table(self.idx.post);
        let mut ascender = i16_at(hhea, 4).unwrap_or(0);
        let mut descender = i16_at(hhea, 6).unwrap_or(0);
        let mut line_gap = i16_at(hhea, 8).unwrap_or(0);
        let use_typo = u16_at(os2, 62).is_some_and(|s| s & 0x80 != 0);
        if (use_typo || (ascender == 0 && descender == 0))
            && let (Some(a), Some(d), Some(g)) = (i16_at(os2, 68), i16_at(os2, 70), i16_at(os2, 72))
        {
            ascender = a;
            descender = d;
            line_gap = g;
        }
        let version = u16_at(os2, 0).unwrap_or(0);
        let from_os2 = |pos: usize| {
            if version >= 2 {
                i16_at(os2, pos).filter(|v| *v > 0)
            } else {
                None
            }
        };
        let from_glyph = |c: char| self.glyph(c).and_then(|g| self.bbox(g)).map(|r| r.y_max);
        let upem = i32::from(self.idx.units_per_em);
        let fallback = |num: i32| i16::try_from(upem * num / 1000).unwrap_or(0);
        let cap_height = from_os2(88)
            .or_else(|| from_glyph('H'))
            .unwrap_or_else(|| fallback(700));
        let x_height = from_os2(86)
            .or_else(|| from_glyph('x'))
            .unwrap_or_else(|| fallback(500));
        let italic_angle = u32_at(post, 4).map_or(0.0, |v| {
            // 16.16 fixed point number.
            f64::from(i32::from_be_bytes(v.to_be_bytes())) / 65536.0
        });
        VMetrics {
            units_per_em: self.idx.units_per_em,
            ascender,
            descender,
            line_gap,
            cap_height,
            x_height,
            // An angle in degrees fits in f32 without visible loss.
            italic_angle: italic_angle as f32,
            is_fixed_pitch: u32_at(post, 12).is_some_and(|v| v != 0),
        }
    }

    /// Applies the first single substitution (`GSUB` lookup type 1) of
    /// `feature` that covers `g`.
    pub fn gsub_single(&self, feature: [u8; 4], g: GlyphId) -> Option<GlyphId> {
        let gsub = self.opt_table(self.idx.gsub);
        if gsub.is_empty() {
            return None;
        }
        let lookups = otl::feature_lookups(gsub, feature);
        otl::single_subst(gsub, &lookups, g.0).map(GlyphId)
    }

    /// Applies the first ligature substitution (`GSUB` lookup type 4) of
    /// `feature` that matches the start of `glyphs`.
    ///
    /// The result is the ligature glyph and the number of input glyphs that
    /// it replaces.
    pub fn gsub_ligature(&self, feature: [u8; 4], glyphs: &[GlyphId]) -> Option<(GlyphId, usize)> {
        let gsub = self.opt_table(self.idx.gsub);
        if gsub.is_empty() {
            return None;
        }
        let lookups = otl::feature_lookups(gsub, feature);
        let ids: Vec<u16> = glyphs.iter().map(|g| g.0).collect();
        otl::ligature_subst(gsub, &lookups, &ids).map(|(g, n)| (GlyphId(g), n))
    }
}
