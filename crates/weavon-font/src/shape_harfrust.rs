use std::collections::HashSet;
use std::ops::Range;

use harfrust::{Feature, Language, Script, ShaperInstance, Tag, UnicodeBuffer, Variation, script};

use crate::error::FontError;
use crate::face::{Face, GlyphId};
use crate::fallback::{grapheme_clusters, is_cluster_visible};
use crate::nfc::normalize_nfc;
use crate::reader::{offset32_at, tail, u16_at};
use crate::shape::FontStack;
use crate::text::Direction;
use crate::variations::VariationSetting;

/// Noto Nastaliq Urdu has 2510 subtables in the lookups of `GSUB`.
const MAX_LOOKUP_SUBTABLES: usize = 1 << 15;

/// The fonts of macOS have up to 138 subtables in `morx` or `kerx`.
const MAX_APPLE_SUBTABLES: usize = 1 << 10;

/// The value of one OpenType feature, as in `font-feature-settings` of CSS.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FontFeature {
    /// The tag of the feature, for example `*b"smcp"`.
    pub tag: [u8; 4],
    /// 0 stops the feature and 1 starts it. For a feature with alternatives,
    /// a higher value selects an alternative.
    pub value: u32,
}

/// The settings of [`shape_harfrust`]. The default uses the standard features
/// of each script.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ShapeOptions<'a> {
    /// The features to start or to stop, in addition to the standard features.
    pub features: &'a [FontFeature],
    /// The ISO 15924 tag of the script, for example `*b"Deva"`. `None` finds
    /// the script of each part of the run from its characters.
    pub script: Option<[u8; 4]>,
    /// The BCP 47 tag of the language, for example `sr`. Some fonts have other
    /// glyphs for some languages.
    pub language: Option<&'a str>,
    /// The axis values of the variable fonts in the stack. An axis that a font
    /// does not have has no effect. The outlines of [`crate::Face`] are always
    /// the outlines of the default instance.
    pub variations: &'a [VariationSetting],
}

/// One glyph of a [`PositionedRun`]. All distances are in font units of its
/// font.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PositionedGlyph {
    /// The index of the font in the [`FontStack`].
    pub face: usize,
    /// The glyph in that font.
    pub glyph: GlyphId,
    /// The byte range of the source text of the glyph in the run. Several
    /// glyphs can share one range.
    pub cluster: Range<usize>,
    /// The distance to the origin of the next glyph.
    pub advance: i32,
    /// The distance that the glyph moves to the right of its origin. It does
    /// not move the next glyph.
    pub x_offset: i32,
    /// The distance that the glyph moves up from its origin.
    pub y_offset: i32,
}

/// The result of [`shape_harfrust`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PositionedRun {
    /// The direction of the run.
    pub direction: Direction,
    /// The glyphs in visual order (left to right).
    pub glyphs: Vec<PositionedGlyph>,
    /// The characters that no font has, each once. They use `.notdef` of a
    /// font.
    pub missing_chars: Vec<char>,
}

struct Part {
    range: Range<usize>,
    face: Option<usize>,
    script: Option<Script>,
}

/// Shapes one run of text with one direction and all lookups of the fonts.
///
/// The function applies the substitutions and positions of `GSUB` and `GPOS`
/// for all scripts, for example conjuncts, reordering, ligatures and marks on
/// their bases. Each grapheme cluster uses the first font of `stack` that has
/// all its characters. `run` is in logical order; the result is in visual
/// order.
///
/// Use [`crate::shape`] when the text needs only character mapping, Arabic
/// joining and kerning.
///
/// The result is not always equal to the result of HarfBuzz. ADR 46 in
/// `docs/ADR.md` lists the fonts with a difference.
///
/// # Errors
///
/// Returns [`FontError::BadTable`] when the shaper cannot read a font, or when
/// a font has too many subtables.
pub fn shape_harfrust(
    run: &str,
    stack: &FontStack,
    direction: Direction,
    options: &ShapeOptions<'_>,
) -> Result<PositionedRun, FontError> {
    let mut parts = split_run(run, stack, options);
    if direction == Direction::Rtl {
        parts.reverse();
    }
    let features: Vec<Feature> = options
        .features
        .iter()
        .map(|f| Feature::new(Tag::new(&f.tag), f.value, ..))
        .collect();
    let language: Option<Language> = options.language.and_then(|tag| tag.parse().ok());

    let mut glyphs: Vec<PositionedGlyph> = Vec::new();
    let mut buffer = UnicodeBuffer::new();
    for part in parts {
        let face = part.face.unwrap_or(0);
        let Some(data) = stack.faces.get(face) else {
            break;
        };
        let (font, shaper) = data.shaper()?;
        let variations = options.variations.iter().map(|setting| Variation {
            tag: Tag::new(&setting.tag),
            value: setting.value as f32,
        });
        let instance = ShaperInstance::from_variations(&font, variations);
        let shaper = shaper.shaper(&font).instance(Some(&instance)).build();

        let Range { start, end } = part.range;
        buffer.push_str(run.get(start..end).unwrap_or_default());
        buffer.set_pre_context(run.get(..start).unwrap_or_default());
        buffer.set_post_context(run.get(end..).unwrap_or_default());
        buffer.set_direction(match direction {
            Direction::Ltr => harfrust::Direction::LeftToRight,
            Direction::Rtl => harfrust::Direction::RightToLeft,
        });
        buffer.set_script(part.script.unwrap_or(script::UNKNOWN));
        if let Some(language) = &language {
            buffer.set_language(language.clone());
        }
        let settings = harfrust::ShapeOptions::new().features(&features);
        let shaped = shaper.shape(buffer, settings);

        let first = glyphs.len();
        let results = shaped.glyph_infos().iter().zip(shaped.glyph_positions());
        glyphs.extend(results.map(|(info, position)| {
            let cluster = start + info.cluster as usize;
            PositionedGlyph {
                face,
                glyph: GlyphId(u16::try_from(info.glyph_id).unwrap_or(0)),
                cluster: cluster..end,
                advance: position.x_advance,
                x_offset: position.x_offset,
                y_offset: position.y_offset,
            }
        }));
        let new = glyphs.iter_mut().skip(first);
        match direction {
            Direction::Ltr => end_clusters(new.rev()),
            Direction::Rtl => end_clusters(new),
        }
        buffer = shaped.clear();
    }
    Ok(PositionedRun {
        direction,
        missing_chars: missing_chars(run, stack, &glyphs),
        glyphs,
    })
}

/// Limits the memory of the shaper, which stores data for each subtable of a
/// font. The lookups of a font can share one long list of subtables, so the
/// size of the font is not a limit.
pub(crate) fn check_subtables(face: &Face<'_>) -> Result<(), FontError> {
    type Count = fn(&[u8]) -> Option<usize>;
    let tables: [([u8; 4], Count, usize); 4] = [
        (*b"GSUB", lookup_subtables, MAX_LOOKUP_SUBTABLES),
        (*b"GPOS", lookup_subtables, MAX_LOOKUP_SUBTABLES),
        (*b"morx", morx_subtables, MAX_APPLE_SUBTABLES),
        (*b"kerx", |kerx| offset32_at(kerx, 4), MAX_APPLE_SUBTABLES),
    ];
    for (tag, count, limit) in tables {
        let count = face.find_table(tag).and_then(count);
        if count.is_some_and(|count| count > limit) {
            return Err(FontError::BadTable {
                tag,
                reason: "the table has too many subtables for the shaper",
            });
        }
    }
    Ok(())
}

fn lookup_subtables(table: &[u8]) -> Option<usize> {
    let lookups = tail(table, usize::from(u16_at(table, 8)?))?;
    let count = usize::from(u16_at(lookups, 0)?);
    let subtables = (0..count).filter_map(|index| {
        let lookup = usize::from(u16_at(lookups, 2 + 2 * index)?);
        u16_at(lookups, lookup + 4).map(usize::from)
    });
    Some(subtables.sum())
}

fn morx_subtables(morx: &[u8]) -> Option<usize> {
    let mut chain = tail(morx, 8)?;
    let mut total = 0_usize;
    for _ in 0..offset32_at(morx, 4)? {
        let (Some(length), Some(count)) = (offset32_at(chain, 4), offset32_at(chain, 12)) else {
            break;
        };
        total = total.saturating_add(count);
        chain = tail(chain, length.max(16)).unwrap_or_default();
    }
    Some(total)
}

fn end_clusters<'a>(glyphs_from_text_end: impl Iterator<Item = &'a mut PositionedGlyph>) {
    let mut last: Option<Range<usize>> = None;
    for glyph in glyphs_from_text_end {
        if let Some(last) = last {
            glyph.cluster.end = if glyph.cluster.start == last.start {
                last.end
            } else {
                last.start
            };
        }
        last = Some(glyph.cluster.clone());
    }
}

fn missing_chars(run: &str, stack: &FontStack, glyphs: &[PositionedGlyph]) -> Vec<char> {
    let mut seen = HashSet::new();
    glyphs
        .iter()
        .filter(|glyph| glyph.glyph == GlyphId(0))
        .flat_map(|glyph| run.get(glyph.cluster.clone()).unwrap_or_default().chars())
        .filter(|&c| is_cluster_visible(c) && stack.resolve_char(c).is_none() && seen.insert(c))
        .collect()
}

fn split_run(run: &str, stack: &FontStack, options: &ShapeOptions<'_>) -> Vec<Part> {
    let given = options
        .script
        .and_then(|tag| Script::from_iso15924_tag(Tag::new(&tag)));
    let mut probe = UnicodeBuffer::new();
    let mut parts: Vec<Part> = Vec::new();
    for range in grapheme_clusters(run) {
        let text = run.get(range.clone()).unwrap_or_default();
        let script = given.or_else(|| script_of(&mut probe, text));
        let whole = stack
            .resolve_cluster(&normalize_nfc(text))
            .or_else(|| stack.resolve_cluster(text));
        if whole.is_some() {
            add_text(&mut parts, range, whole, script);
            continue;
        }
        for (at, c) in text.char_indices() {
            let face =
                is_cluster_visible(c).then(|| stack.resolve_char(c).map_or(0, |(face, _)| face));
            let start = range.start + at;
            add_text(&mut parts, start..start + c.len_utf8(), face, script);
        }
    }
    parts
}

fn add_text(
    parts: &mut Vec<Part>,
    range: Range<usize>,
    face: Option<usize>,
    script: Option<Script>,
) {
    let mut new = Part {
        range,
        face,
        script,
    };
    if let Some(last) = parts.last_mut() {
        let same_face = last.face.is_none() || new.face.is_none() || last.face == new.face;
        let same_script =
            last.script.is_none() || new.script.is_none() || last.script == new.script;
        new.face = new.face.or(last.face);
        new.script = new.script.or(last.script);
        if same_face && same_script {
            new.range.start = last.range.start;
            *last = new;
            return;
        }
    }
    parts.push(new);
}

fn script_of(probe: &mut UnicodeBuffer, text: &str) -> Option<Script> {
    probe.clear();
    probe.push_str(text);
    probe.guess_segment_properties();
    Some(probe.script()).filter(|&found| found != script::UNKNOWN)
}
