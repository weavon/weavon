use crate::Result;
use crate::lists::CollectVec as _;
use std::path::Path;

use weavon_cos::{EmbeddedFont, FontFormat};
use weavon_font::{Face, FontLimits, GlyphSet, SubsetFormat, subset};

use super::MAX_BYTES;
use super::edit::failed;
use crate::subcommands::publish::read;

/// Returns a font with a glyph for each character of `text` other than a
/// line break. Arimo comes first, then the font packs of
/// `weavon setup --fonts`, then one installed system font.
#[cold]
#[inline(never)]
pub(super) fn covering(text: &str) -> Result<Option<EmbeddedFont>> {
    let covers = |face: &Face<'_>| {
        text.chars()
            .all(|c| matches!(c, '\n' | '\r') || has_glyph(face, c))
    };
    let packs = weavon_pdf::embedded_font_pack_paths(&crate::default_user_data_dir());
    let installed = packs
        .iter()
        .filter_map(|path| read(Path::new(path), MAX_BYTES).ok());
    for data in std::iter::once(weavon_data::fonts::arimo_regular().to_vec()).chain(installed) {
        let Ok(face) = Face::parse(&data, &FontLimits::default()) else {
            continue;
        };
        if covers(&face) {
            return embedded(&face, text).map(Some);
        }
    }
    let mut context = weavon::Context::new(Box::new(weavon::NativeHost));
    match weavon_pdf::system_font_covering(&mut context, text) {
        Some(face) if covers(&face.face()) => embedded(&face.face(), text).map(Some),
        _ => Ok(None),
    }
}

fn has_glyph(face: &Face<'_>, c: char) -> bool {
    face.glyph(c).is_some_and(|glyph| glyph.0 != 0)
}

#[cold]
#[inline(never)]
fn embedded(face: &Face<'_>, text: &str) -> Result<EmbeddedFont> {
    let found: Vec<_> = text
        .chars()
        .filter_map(|c| Some((c, face.glyph(c).filter(|glyph| glyph.0 != 0)?)))
        .collect_vec();
    let mut used = GlyphSet::new();
    for &(c, glyph) in &found {
        let chars = used.entry_or_default(glyph);
        if chars.is_empty() {
            chars.push(c);
        }
    }
    let sub = subset(face, &used).map_err(failed)?;
    let em = 1000.0 / f64::from(sub.units_per_em);
    let mut font = EmbeddedFont::new(face.postscript_name().unwrap_or_default(), sub.bytes);
    if sub.format == SubsetFormat::Cff {
        font.format = FontFormat::Cff;
    }
    for (c, glyph) in found {
        if let Some(&id) = sub.gid_map.get(&glyph) {
            let advance = f64::from(face.advance(glyph)) * em;
            font.glyphs.insert(c, (id, advance));
        }
    }
    let metrics = face.metrics();
    font.ascent = f64::from(metrics.ascender) * em;
    font.descent = f64::from(metrics.descender) * em;
    font.cap_height = f64::from(metrics.cap_height) * em;
    font.italic_angle = f64::from(metrics.italic_angle);
    font.bbox = [0.0, font.descent, 1000.0, font.ascent];
    for rect in used.keys().filter_map(|&glyph| face.bbox(glyph)) {
        let [left, bottom, right, top] = &mut font.bbox;
        *left = left.min(f64::from(rect.x_min) * em);
        *bottom = bottom.min(f64::from(rect.y_min) * em);
        *right = right.max(f64::from(rect.x_max) * em);
        *top = top.max(f64::from(rect.y_max) * em);
    }
    Ok(font)
}
