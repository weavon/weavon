//! The glyphs that a font draws in color layers or as PNG images. A PDF
//! cannot embed them as a font program, so each one is a picture.

use std::collections::HashMap;

use weavon_font::{Color, FaceData, GlyphBitmap, GlyphId, PaintOp};

/// The number of pictures that one [`Variant`](super::Variant) has.
pub const PICTURES_PER_FONT: usize = 256;

/// The size of the images. A glyph of 10 points then has more than 900 dots
/// for each inch.
const PIXELS_PER_EM: u16 = 128;

/// The pictures of one face that the text uses, in the order of first use.
#[derive(Default)]
pub struct Pictures {
    has_pictures: bool,
    glyphs: Vec<(GlyphId, Vec<char>)>,
    places: HashMap<GlyphId, usize>,
}

impl Pictures {
    pub(super) fn new(face: &FaceData) -> Self {
        Self {
            has_pictures: face.face().has_pictures(),
            ..Self::default()
        }
    }

    pub(super) fn without_usage(&self) -> Self {
        Self {
            has_pictures: self.has_pictures,
            ..Self::default()
        }
    }

    pub(super) fn has_pictures(&self) -> bool {
        self.has_pictures
    }

    /// Returns each glyph with its text from the place `first`, for one
    /// font resource.
    pub fn from(&self, first: usize) -> impl Iterator<Item = &(GlyphId, Vec<char>)> {
        self.glyphs.iter().skip(first).take(PICTURES_PER_FONT)
    }

    pub(super) fn glyph(&self, place: usize) -> Option<GlyphId> {
        self.glyphs.get(place).map(|&(glyph, _)| glyph)
    }

    pub(super) fn text(&self, glyph: GlyphId) -> Option<&[char]> {
        let (_, text) = self.glyphs.get(*self.places.get(&glyph)?)?;
        Some(text)
    }

    /// Records the use of `glyph` for `text`. Returns its place, and `false`
    /// when an earlier use has a different text. Returns `None` for a glyph
    /// that has no picture.
    pub(super) fn record(
        &mut self,
        face: &FaceData,
        glyph: GlyphId,
        text: &[char],
    ) -> Option<(usize, bool)> {
        if let Some(&place) = self.places.get(&glyph) {
            let (_, first) = self.glyphs.get(place)?;
            return Some((place, first == text));
        }
        // A font of images has no outline, also not for a space.
        if !(self.has_pictures
            && (face.is_bitmap_only() || picture(face, glyph, Color::BLACK).is_some()))
        {
            return None;
        }
        let place = self.glyphs.len();
        self.places.insert(glyph, place);
        self.glyphs.push((glyph, text.to_vec()));
        Some((place, true))
    }

    pub(super) fn clear(&mut self) {
        self.glyphs.clear();
        self.places.clear();
    }
}

/// What a font draws for one glyph in place of an outline.
pub enum Picture<'a> {
    /// The steps of color layers.
    Layers(Vec<PaintOp>),
    /// A PNG image.
    Image(GlyphBitmap<'a>),
}

/// Returns the picture of `glyph`, with `foreground` as the text color, or
/// `None` when the outline shows the glyph.
pub fn picture(face: &FaceData, glyph: GlyphId, foreground: Color) -> Option<Picture<'_>> {
    let data = face.face();
    let layers = data.color_glyph(glyph, 0, foreground).ok().flatten();
    // The outline is better than layers that leave out a part.
    match layers.filter(|glyph| glyph.complete) {
        Some(glyph) => Some(Picture::Layers(glyph.ops)),
        None => (data.glyph_bitmap(glyph, PIXELS_PER_EM)).map(Picture::Image),
    }
}
