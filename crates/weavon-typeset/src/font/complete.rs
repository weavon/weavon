//! The complex scripts with all lookups of their fonts.

use weavon_font::{
    PositionedGlyph, ShapeOptions, ShapedGlyph, paragraph_direction, shape_harfrust,
};

use super::*;

/// Returns `true` for a character of a script that needs more than one glyph
/// for each character, and for a mark. Other text keeps the basic shaper, so
/// its lines are the same with and without this feature.
fn needs_all_lookups(c: char) -> bool {
    matches!(
        u32::from(c),
        0x0300..=0x036F
            | 0x0590..=0x109F
            | 0x1700..=0x18AF
            | 0x1900..=0x1AFF
            | 0x1B00..=0x1CFF
            | 0x1DC0..=0x1DFF
            | 0x20D0..=0x20FF
            | 0xA800..=0xA82F
            | 0xA840..=0xA95F
            | 0xA980..=0xAAFF
            | 0xABC0..=0xABFF
            | 0xFB1D..=0xFDFF
            | 0xFE70..=0xFEFC
            | 0x1_0A00..=0x1_0D3F
            | 0x1_0F30..=0x1_0FDF
            | 0x1_1000..=0x1_1FFF
            | 0x1_E900..=0x1_E95F
    )
}

/// The number of characters of a cluster that get their own glyph. The search
/// compares each glyph with each character, and a text can have many marks on
/// one letter.
const MAX_SEARCHED_CHARS: usize = 64;

impl Fonts {
    /// Places the glyphs of the NFC text `norm` with all lookups of the fonts.
    /// Returns `None` for a text that does not need them, or when the shaper
    /// cannot read a font.
    pub(super) fn place_complete(
        &self,
        norm: &str,
        stack: &FontStack,
        order: &[usize],
        dir: Direction,
    ) -> Option<(Vec<Placed>, Vec<char>)> {
        if !norm.chars().any(needs_all_lookups) {
            return None;
        }
        // A width does not depend on the direction of the caller, but the
        // letters of a right-to-left script join only in their own direction.
        let dir = match paragraph_direction(norm) {
            Direction::Rtl => Direction::Rtl,
            Direction::Ltr => dir,
        };
        let shaped = shape_harfrust(norm, stack, dir, &ShapeOptions::default()).ok()?;
        let placed = (shaped.glyphs.iter())
            .filter_map(|glyph| self.positioned(norm, glyph, order, dir))
            .collect();
        Some((placed, shaped.missing_chars))
    }

    fn positioned(
        &self,
        norm: &str,
        glyph: &PositionedGlyph,
        order: &[usize],
        dir: Direction,
    ) -> Option<Placed> {
        let face = self.faces.get(*order.get(glyph.face)?)?;
        let data = face.data.face();
        let advance = data.advance(glyph.glyph);
        let mut chars = norm.get(glyph.cluster.clone())?.chars();
        let mirrored = dir == Direction::Rtl
            && matches!((chars.next(), chars.next()), (Some(c), None) if mirror_bidi_char(c).is_some());
        let kern = glyph.advance - i32::from(advance);
        let shaped = ShapedGlyph {
            face: glyph.face,
            glyph: glyph.glyph,
            cluster: glyph.cluster.clone(),
            advance,
            kern: i16::try_from(kern).unwrap_or(if kern < 0 { i16::MIN } else { i16::MAX }),
            mirrored,
        };
        let mut placed = self.placed(norm, &shaped, order)?;
        placed.complete = true;
        if !placed.substitute {
            let upem = f64::from(data.units_per_em().max(1));
            placed.offset = [glyph.x_offset, glyph.y_offset].map(|units| f64::from(units) / upem);
        }
        Some(placed)
    }

    /// Records the glyphs and returns the glyph runs. A word gets
    /// `/ActualText` when a glyph does not stand for its own characters, or
    /// when a glyph is not on the pen, because a reader then sees a gap.
    pub(super) fn complete_runs(
        &mut self,
        placed: &[Placed],
        norm: &str,
        font: Font,
        dir: Direction,
    ) -> Vec<GlyphRun> {
        let text_of = |glyph: &Placed| norm.get(glyph.cluster.clone()).unwrap_or_default();
        let blank = |glyph: &Placed| text_of(glyph).chars().all(char::is_whitespace);
        let ends_word = |glyph: &Placed| glyph.mirrored || blank(glyph);
        let mut runs = Vec::new();
        for word in placed.chunk_by(|a, b| !ends_word(a) && !ends_word(b)) {
            let mut text = String::new();
            let mut codes = Vec::with_capacity(word.len());
            let mut plain = true;
            for cluster in word.chunk_by(|a, b| a.cluster == b.cluster) {
                let mut chars: Vec<char> = cluster.first().map_or("", text_of).chars().collect();
                // The glyphs are in visual order, so the text is too.
                if dir == Direction::Rtl {
                    chars.reverse();
                }
                let mut own_text = Vec::new();
                for (glyph, own) in cluster.iter().zip(self.own_texts(cluster, &chars)) {
                    plain &= glyph.offset == [0.0; 2] && !glyph.mirrored;
                    own_text.extend_from_slice(&own);
                    let record = self.record(glyph, &own, font);
                    codes.push(record.map(|(variant, code, mapped)| {
                        plain &= mapped;
                        (variant, code)
                    }));
                }
                if cluster.iter().any(|glyph| glyph.substitute) {
                    text.extend(&own_text);
                } else {
                    plain &= own_text == chars;
                    text.extend(&chars);
                }
            }
            let mut actual = Some(text);
            for (glyph, code) in word.iter().zip(codes) {
                let Some(code) = code else {
                    continue;
                };
                let text = match actual.take() {
                    _ if plain => RunText::Glyphs,
                    Some(actual) => RunText::Actual(actual),
                    None => RunText::Joined,
                };
                text_runs::push_glyph(&mut runs, glyph, code, text);
            }
        }
        runs
    }

    /// Returns the text that `/ToUnicode` gives for each glyph of a cluster
    /// with the characters `text`. A glyph that is the glyph of a character has
    /// this character, so that other words can use it without `/ActualText`.
    /// The other glyphs share the other characters in their order.
    fn own_texts(&self, cluster: &[Placed], text: &[char]) -> Vec<Vec<char>> {
        let mut rest: Vec<char> = text.iter().copied().take(MAX_SEARCHED_CHARS).collect();
        let mut texts: Vec<Vec<char>> = (cluster.iter())
            .map(|glyph| {
                if glyph.substitute {
                    return vec!['?'];
                }
                if let ([c], true) = (text, glyph.mirrored) {
                    return vec![mirror_bidi_char(*c).unwrap_or(*c)];
                }
                let face = self.faces.get(glyph.face).map(|face| face.data.face());
                let shows =
                    |&c: &char| face.and_then(|face| face.glyph(c)) == Some(GlyphId(glyph.glyph));
                let place = rest.iter().position(shows);
                place.map(|place| rest.remove(place)).into_iter().collect()
            })
            .collect();
        let mut open = texts.iter().filter(|own| own.is_empty()).count();
        let mut rest = rest.into_iter();
        for own in texts.iter_mut().filter(|own| own.is_empty()) {
            // The first glyph is the base with its joiners.
            let count = (rest.len() + 1).saturating_sub(open).max(1);
            own.extend(rest.by_ref().take(count));
            open -= 1;
            if own.is_empty() {
                // PDF/A needs a text for each glyph.
                own.push('\u{200B}');
            }
        }
        texts
    }
}
