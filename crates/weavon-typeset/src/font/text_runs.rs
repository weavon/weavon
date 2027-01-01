use super::*;
use crate::display::Turn;
use weavon_ast::SortColdFn as _;
use weavon_ast::slicing::EditExt as _;

impl Fonts {
    pub(crate) fn has_outline(&self, c: char) -> bool {
        self.faces.iter().any(|face| {
            let face = face.data.face();
            face.glyph(c).is_some() && !face.has_pictures()
        })
    }

    /// Returns the width of a text at size 1, resolving shared CJK punctuation
    /// from CJK fallback faces first when fallback faces are loaded.
    pub(crate) fn measure_prefer_cjk(&mut self, text: &str, font: Font) -> f64 {
        if self.cjk_stacks.is_none() {
            return self.measure(text, font);
        }
        let mut chars = text.chars();
        if let (Some(c), None) = (chars.next(), chars.next())
            && let Some((_, _, adv)) = self.resolve_char_fast(c, font, true)
        {
            return adv;
        }
        let (placed, _, _) = self.place_with_cjk_pref(text, font, Direction::Ltr, true);
        placed.iter().map(|glyph| glyph.advance + glyph.kern).sum()
    }

    /// Returns the ink `(ascent, descent)` of `text` at size 1 from glyph
    /// outlines (`glyf` or `CFF`), or `None` when no glyph has an outline.
    #[inline(never)]
    pub(crate) fn ink_bounds(
        &self,
        text: &str,
        font: Font,
        prefer_cjk: bool,
    ) -> Option<(f64, f64)> {
        let (placed, _, _) = self.place_with_cjk_pref(text, font, Direction::Ltr, prefer_cjk);
        self.placed_vertical_bounds(&placed, true)
    }

    /// Returns the width, the ascent and the descent of a text at size 1.
    /// The call records no glyph use.
    pub(crate) fn extent(&self, text: &str, font: Font) -> Extent {
        self.extent_with_dir(text, font, Direction::Ltr)
    }

    /// Returns the width, the ascent and the descent of a text at size 1 shaped
    /// in the given direction. The call records no glyph use.
    #[inline(never)]
    pub(crate) fn extent_with_dir(&self, text: &str, font: Font, dir: Direction) -> Extent {
        let (placed, _, _) = self.place(text, font, dir);
        let width = placed.iter().map(|glyph| glyph.advance + glyph.kern).sum();
        let (ascent, descent) = self
            .placed_vertical_bounds(&placed, false)
            .unwrap_or((0.0, 0.0));
        Extent {
            width,
            ascent,
            descent,
        }
    }

    #[inline(never)]
    fn placed_vertical_bounds(&self, placed: &[Placed], ink_box: bool) -> Option<(f64, f64)> {
        let mut found = false;
        let mut ascent = 0.0f64;
        let mut descent = 0.0f64;
        for glyph in placed {
            let Some(face_entry) = self.faces.get(glyph.face) else {
                continue;
            };
            let data = face_entry.data.face();
            let upem = f64::from(data.units_per_em().max(1));
            let bbox = if ink_box {
                data.ink_box(GlyphId(glyph.glyph))
            } else {
                data.bbox(GlyphId(glyph.glyph))
            };
            if let Some(bbox) = bbox {
                found = true;
                let [_, rise] = glyph.offset;
                let asc = (f64::from(bbox.y_max) / upem + rise) * glyph.scale;
                let desc = (-f64::from(bbox.y_min) / upem - rise) * glyph.scale;
                ascent = ascent.max(asc);
                descent = descent.max(desc);
            }
        }
        found.then_some((ascent, descent))
    }

    /// Returns the width of a text at size 1 shaped in the given direction.
    /// The call records no glyph use.
    pub fn measure_with_dir(&self, text: &str, font: Font, dir: Direction) -> f64 {
        let (placed, _, _) = self.place(text, font, dir);
        placed.iter().map(|glyph| glyph.advance + glyph.kern).sum()
    }

    /// Returns the width of a text at size 1, from a cache.
    pub fn measure(&mut self, text: &str, font: Font) -> f64 {
        if let Some(width) = self.plain_width(text, font) {
            return width;
        }
        let mut chars = text.chars();
        if let (Some(c), None) = (chars.next(), chars.next())
            && let Some((_, _, adv)) = self.resolve_char_fast(c, font, false)
        {
            return adv;
        }
        if let Some(&width) = self
            .widths
            .iter()
            .find(|(f, _)| *f == font)
            .and_then(|(_, cache)| cache.get(text))
        {
            return width;
        }
        let width = self.extent(text, font).width;
        if self.cached_widths >= MAX_CACHED_WIDTHS {
            self.widths.clear();
            self.cached_widths = 0;
        }
        match self.widths.iter_mut().find(|(f, _)| *f == font) {
            Some((_, cache)) => {
                cache.insert(text.into(), width);
            }
            None => {
                let mut cache = HashMap::new();
                cache.insert(text.into(), width);
                self.widths.push((font, cache));
            }
        }
        self.cached_widths += 1;
        width
    }

    /// Shapes a text, records its glyphs and returns the glyph runs.
    pub(crate) fn runs(&mut self, text: &str, font: Font, dir: Direction) -> Vec<GlyphRun> {
        let runs = self.runs_with_cjk_pref(text, font, dir, false);
        // A hidden space needs a font that the document embeds.
        let outlined = |run: &GlyphRun| {
            let variant = self.variants.get(run.variant);
            variant.is_some_and(|v| self.faces.get(v.face).is_some_and(|face| face.outlined))
        };
        if text != " " || !runs.iter().any(outlined) {
            return runs;
        }
        let Some(face) = self.faces.first_mut() else {
            return runs;
        };
        let Some(space) = face.data.face().glyph(' ') else {
            return runs;
        };
        face.maps_to(space, &[' ']);
        vec![GlyphRun {
            variant: self.variant(0, Font::REGULAR),
            glyphs: vec![(space.0, 0)],
            scale: 1.0,
            lead: 0,
            rise: 0.0,
            text: RunText::Glyphs,
        }]
    }

    pub(super) fn runs_with_cjk_pref(
        &mut self,
        text: &str,
        font: Font,
        dir: Direction,
        prefer_cjk: bool,
    ) -> Vec<GlyphRun> {
        let (placed, missing, norm) = self.place_with_cjk_pref(text, font, dir, prefer_cjk);
        for c in missing {
            if !c.is_control()
                && !is_format(c)
                && !c.is_whitespace()
                && let Err(pos) = self.missing.binary_search(&c)
            {
                self.missing.insert_at(pos, c);
            }
        }
        #[cfg(feature = "shaper-harfrust")]
        if placed.iter().any(|glyph| glyph.by_harfrust) {
            return self.complete_runs(&placed, &norm, font, dir);
        }
        let mut runs: Vec<GlyphRun> = Vec::new();
        for glyph in &placed {
            let mut chars: Vec<char> = if glyph.substitute {
                vec!['?']
            } else {
                norm.get(glyph.cluster.clone())
                    .map(|s| s.chars().collect())
                    .unwrap_or_default()
            };
            // Only record a complex-shaper warning when at least one glyph of
            // that script actually rendered instead of falling back to `?`.
            if !glyph.substitute {
                for &c in &chars {
                    if let Some(script) = needs_complex_shaper(c)
                        && !self.complex.contains(&script)
                    {
                        self.complex.push(script);
                    }
                }
            }
            // In visual-order RTL PDF streams, multi-character ligatures (such
            // as lam-alef or Allah) must emit their Unicode characters in
            // visual left-to-right order so readers reversing the RTL span
            // recover the logical string cleanly.
            if dir == Direction::Rtl && !glyph.substitute && !glyph.mirrored && chars.len() > 1 {
                chars.reverse();
            }
            // A glyph that a font shares between characters, for example
            // U+2044 and U+2215 in Arimo, gets its other texts as
            // `/ActualText`. A mirrored RTL bracket keeps its visual character
            // in `/ToUnicode` (so LTR uses of the same glyph stay accurate) and
            // always carries its logical character in `/ActualText`.
            let visual = (chars.first().filter(|_| glyph.mirrored))
                .map(|&c| [mirror_bidi_char(c).unwrap_or(c)]);
            let own = visual.as_ref().map_or(&chars[..], |visual| visual);
            let Some((variant, code, mapped)) = self.record(glyph, own, font) else {
                continue;
            };
            let text = if mapped && visual.is_none() {
                RunText::Glyphs
            } else {
                RunText::Actual(chars.iter().collect())
            };
            push_glyph(&mut runs, glyph, (variant, code), text);
        }
        runs
    }

    /// Records the use of a glyph for `text`. Returns its font resource, its
    /// code, and `false` when an earlier use has a different text, which
    /// `/ToUnicode` keeps.
    pub(super) fn record(
        &mut self,
        glyph: &Placed,
        text: &[char],
        font: Font,
    ) -> Option<(usize, u16, bool)> {
        let face = self.faces.get_mut(glyph.face)?;
        let id = GlyphId(glyph.glyph);
        if let Some((place, mapped)) = face.pictures.record(&face.data, id, text) {
            let code = place % PICTURES_PER_FONT;
            let variant = self.picture_variant(glyph.face, place - code);
            return Some((variant, code as u16, mapped));
        }
        let mapped = face.maps_to(id, text);
        Some((self.variant(glyph.face, font), glyph.glyph, mapped))
    }

    pub(crate) fn math_face(&self) -> Option<weavon_font::Face<'_>> {
        Some(self.faces.get(self.math?)?.data.face())
    }

    pub(crate) fn math_object(
        &mut self,
        glyphs: &[(GlyphId, char)],
        size: f64,
        color: Rgb,
        at: (f64, f64),
    ) -> Option<TextObject> {
        let face = self.math?;
        let entry = self.faces.get_mut(face)?;
        let mut mapped = true;
        for &(glyph, c) in glyphs {
            mapped &= entry.maps_to(glyph, &[c]);
        }
        let variant = self.variant(face, Font::REGULAR);
        Some(TextObject {
            color,
            bold_width: None,
            origin: Some(Origin {
                at: at.into(),
                turn: Turn::Inline,
                skew: 0.0,
                block_scale: 1.0,
            }),
            actual: (!mapped).then(|| glyphs.iter().map(|&(_, c)| c).collect()),
            runs: vec![TextRun {
                font: self.variants.get(variant)?.id,
                size,
                bold: false,
                origin: None,
                letter_spacing: None,
                rise: 0.0,
                text: RunText::Glyphs,
                glyphs: glyphs.iter().map(|(glyph, _)| glyph.0).collect(),
                gaps: Vec::new(),
                written: None,
            }],
        })
    }

    /// Returns a space glyph that fills `width` points from `at`. A drawn
    /// symbol needs it, because a reader skips an `/ActualText` span that has
    /// no glyph.
    pub(crate) fn hidden_glyph(
        &mut self,
        size: f64,
        width: f64,
        at: (f64, f64),
    ) -> Option<HiddenGlyph> {
        let runs = self.runs(" ", Font::REGULAR, Direction::Ltr);
        let run = runs.first()?;
        let glyph = run.glyphs.first()?.0;
        let variant = self.variants.get(run.variant)?;
        let face = self.faces.get(variant.face)?;
        let data = face.data.face();
        let advance = data.advance(face.glyph_of(variant.codes, glyph));
        let em = f64::from(advance) / f64::from(data.units_per_em().max(1)) * size;
        Some(HiddenGlyph {
            font: variant.id,
            size,
            inline_scale: if em > 0.0 {
                (width / em).clamp(0.1, 100.0)
            } else {
                1.0
            },
            at: at.into(),
            glyph,
        })
    }

    /// Draws `text` with its baseline start at `at`, in points. `stretch`
    /// scales the glyphs along the block axis.
    #[expect(
        clippy::too_many_arguments,
        reason = "one text object needs each value"
    )]
    pub fn show(
        &mut self,
        out: &mut DisplayList,
        text: &str,
        font: Font,
        size: f64,
        color: Rgb,
        at: (f64, f64),
        dir: Direction,
        stretch: f64,
    ) {
        if let Some(object) = self.text_object(text, font, size, color, at, dir, stretch, false) {
            self.draw(out, object);
        }
    }

    /// Draws a text object like [`Fonts::show`] for glyphs that stand for the
    /// characters `actual`, for example `U+00AD` for a hyphen at a line break
    /// (ISO 32000-1 §14.8.2.2.3).
    #[expect(
        clippy::too_many_arguments,
        reason = "one text object needs each value"
    )]
    pub(crate) fn show_with_actual(
        &mut self,
        out: &mut DisplayList,
        text: &str,
        actual: &str,
        font: Font,
        size: f64,
        color: Rgb,
        at: (f64, f64),
        dir: Direction,
        stretch: f64,
    ) {
        if let Some(mut object) = self.text_object(text, font, size, color, at, dir, stretch, false)
        {
            object.actual = Some(actual.to_owned());
            for run in &mut object.runs {
                run.text = RunText::Glyphs;
            }
            self.draw(out, object);
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "one text object needs each value"
    )]
    pub(crate) fn text_object(
        &mut self,
        text: &str,
        font: Font,
        size: f64,
        color: Rgb,
        at: (f64, f64),
        dir: Direction,
        stretch: f64,
        prefer_cjk: bool,
    ) -> Option<TextObject> {
        if dir == Direction::Ltr
            && !(prefer_cjk && self.has_cjk_fallback())
            && let Some(object) = self.plain_object(text, font, size, color, at, stretch)
        {
            return Some(object);
        }
        let runs = self.runs_with_cjk_pref(text, font, dir, prefer_cjk);
        if runs.is_empty() {
            return None;
        }
        let (mut bold, mut any_italic, mut all_italic) = (false, false, true);
        for variant in runs.iter().filter_map(|run| self.variants.get(run.variant)) {
            bold |= variant.bold;
            any_italic |= variant.italic;
            all_italic &= variant.italic;
        }
        let mixed_italic = any_italic && !all_italic;
        let origin = |inline: f64, italic: bool| Origin {
            at: (inline, at.1).into(),
            turn: Turn::Inline,
            skew: if italic { OBLIQUE * stretch } else { 0.0 },
            block_scale: stretch,
        };
        let mut cursor = at.0;
        let mut shown = Vec::with_capacity(runs.len());
        for run in runs {
            let Some(variant) = self.variants.get(run.variant) else {
                continue;
            };
            let start = cursor;
            if mixed_italic && let Some(face_entry) = self.faces.get(variant.face) {
                let data = face_entry.data.face();
                let upem = f64::from(data.units_per_em().max(1));
                let size = size * run.scale;
                cursor -= f64::from(run.lead) / 1000.0 * size;
                for &(code, adjust) in &run.glyphs {
                    let glyph = face_entry.glyph_of(variant.codes, code);
                    let adv = f64::from(data.advance(glyph)) / upem - f64::from(adjust) / 1000.0;
                    cursor += adv * size;
                }
            }
            let mut glyphs = Vec::with_capacity(run.glyphs.len());
            let mut gaps = Vec::new();
            if run.lead != 0 {
                gaps.push(Gap {
                    glyphs_before: 0,
                    adjust: run.lead,
                });
            }
            for (glyph, adjust) in run.glyphs {
                glyphs.push(glyph);
                if adjust != 0 {
                    gaps.push(Gap {
                        glyphs_before: glyphs.len(),
                        adjust,
                    });
                }
            }
            shown.push(TextRun {
                font: variant.id,
                size: size * run.scale,
                bold: variant.bold,
                origin: mixed_italic.then(|| origin(start, variant.italic)),
                letter_spacing: None,
                rise: run.rise * size * run.scale,
                text: run.text,
                glyphs,
                gaps,
                written: None,
            });
        }
        Some(TextObject {
            color,
            bold_width: bold.then(|| (size * 0.03).max(0.1)),
            origin: (!mixed_italic).then(|| origin(at.0, all_italic)),
            actual: None,
            runs: shown,
        })
    }

    /// Reports the fonts that the document does not embed, the missing glyphs
    /// and the scripts that need a complex shaper, each one time.
    pub fn report(&self, context: &mut Context) {
        for face in &self.faces {
            if !face.outlined || face.used.is_empty() {
                continue;
            }
            context.emit_diagnostic(
                Diagnostic::warning(
                    "W_PDF_FONT_OUTLINED",
                    message(
                        cold_tables::FONT_OUTLINED,
                        &[face.data.postscript_name().unwrap_or("without a name")],
                    ),
                )
                .with_help(cold_tables::text(cold_tables::FONT_OUTLINED_HELP)),
            );
        }
        for script in &self.complex {
            context.emit_diagnostic(
                Diagnostic::warning(
                    "W_PDF_SCRIPT_NEEDS_SHAPER",
                    message(cold_tables::SHAPER_MISSING, &[script]),
                )
                .with_help(cold_tables::text(cold_tables::SHAPER_HELP)),
            );
        }
        type MissingGroup = ((Script, Option<&'static str>), Vec<char>);
        let mut groups: Vec<MissingGroup> = Vec::new();
        for &c in &self.missing {
            let script = Script::of(c);
            let pack = script.pack_for(c);
            let key = (script, pack);
            if let Some((_, chars)) = groups.iter_mut().find(|(k, _)| *k == key) {
                chars.push(c);
            } else {
                groups.push((key, vec![c]));
            }
        }
        groups.sort_cold_fn(|a, b| a.0.cmp(&b.0));
        for ((script, pack), chars) in groups {
            let mut shown = String::new();
            for (idx, &c) in chars.iter().take(8).enumerate() {
                if idx > 0 {
                    shown.push_str(", ");
                }
                shown.push_str("U+");
                let code = u32::from(c);
                let digits = if code > 0xFFFFF {
                    6
                } else if code > 0xFFFF {
                    5
                } else {
                    4
                };
                for shift in (0..digits).rev() {
                    let nib = ((code >> (shift * 4)) & 0xF) as u8;
                    shown.push(char::from(if nib < 10 {
                        b'0' + nib
                    } else {
                        b'A' + (nib - 10)
                    }));
                }
            }
            let more = if chars.len() > 8 { ", ..." } else { "" };
            let count = chars.len();
            let noun = if count == 1 {
                "character"
            } else {
                "characters"
            };
            let mut count_str = String::new();
            weavon_data::push_u64(&mut count_str, count as u64);
            context.emit_diagnostic(
                Diagnostic::warning(
                    "W_PDF_GLYPH_MISSING",
                    message(
                        cold_tables::GLYPH_MISSING,
                        &[
                            &count_str,
                            script.name(),
                            noun,
                            &shown,
                            more,
                            script.missing_font_name(),
                        ],
                    ),
                )
                .with_help(script.help_for(pack)),
            );
        }
    }
}

pub(super) fn push_glyph(
    runs: &mut Vec<GlyphRun>,
    glyph: &Placed,
    (variant, code): (usize, u16),
    text: RunText,
) {
    let thousandths = |distance: f64| (distance * 1000.0).round() as i32;
    let [shift, rise] = glyph.offset;
    let shift = thousandths(shift);
    let after = shift - thousandths(glyph.raw_kern);
    if let Some(run) = runs.last_mut()
        && run.variant == variant
        && (run.scale - glyph.scale).abs() < 1e-6
        && run.rise == rise
        && (text == RunText::Joined || text == RunText::Glyphs && run.text == RunText::Glyphs)
    {
        if let Some((_, before)) = run.glyphs.last_mut() {
            *before -= shift;
        }
        run.glyphs.push((code, after));
        return;
    }
    runs.push(GlyphRun {
        variant,
        glyphs: vec![(code, after)],
        scale: glyph.scale,
        lead: -shift,
        rise,
        text,
    });
}
