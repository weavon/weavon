#![no_main]
//! Parses arbitrary bytes as a font. When the parse succeeds, each lookup,
//! each outline and a subset must finish without a panic, and a TrueType
//! subset must parse again.

use libfuzzer_sys::fuzz_target;
use weavon_font::{
    Collection, Color, Direction, Face, FaceData, FaceStyle, FontLimits, FontStack, GlyphId,
    GlyphSet, MathCorner, MathStretch, PathSink, SubsetFormat, VariationSetting, shape, subset,
};

/// A sink that drops all segments.
struct Null;

impl PathSink for Null {
    fn move_to(&mut self, _: f32, _: f32) {}
    fn line_to(&mut self, _: f32, _: f32) {}
    fn quad_to(&mut self, _: f32, _: f32, _: f32, _: f32) {}
    fn cubic_to(&mut self, _: f32, _: f32, _: f32, _: f32, _: f32, _: f32) {}
    fn close(&mut self) {}
}

/// Small limits keep each run fast.
const LIMITS: FontLimits = FontLimits {
    max_font_bytes: 1 << 20,
    max_collection_bytes: 1 << 20,
    max_collection_faces: 16,
    max_glyphs: 4096,
    max_composite_depth: 8,
    max_table_count: 64,
};

const TEXT: &str = "Aé Ω∑ אב سلام لا ﬁ 日本";

fn read_optional_tables(face: &Face<'_>) {
    let _ = face.embedding_rights();
    if let Ok(Some(math)) = face.math() {
        let _ = (math.constants(), math.min_connector_overlap());
        for g in (0..face.num_glyphs().min(256)).map(GlyphId) {
            let _ = (math.italics_correction(g), math.top_accent_attachment(g));
            let _ = math.is_extended_shape(g);
            for corner in [
                MathCorner::TopRight,
                MathCorner::TopLeft,
                MathCorner::BottomRight,
                MathCorner::BottomLeft,
            ] {
                let _ = math.kern(g, corner).map(|kern| kern.value_at(100));
            }
            for stretch in [MathStretch::Vertical, MathStretch::Horizontal] {
                if let Some(construction) = math.construction(g, stretch) {
                    let _ = construction.variants().count();
                    let _ = construction.assembly().map(|a| a.parts().count());
                }
            }
        }
    }
    if let Ok(Some(variations)) = face.variations() {
        let settings: Vec<VariationSetting> = variations
            .axes()
            .map(|axis| VariationSetting {
                tag: axis.tag,
                value: (axis.min + axis.max) / 3.0,
            })
            .collect();
        let _ = variations.normalize(&settings);
        let _ = variations.instances().count();
    }
    let _ = face.color_palettes();
}

fuzz_target!(|data: &[u8]| {
    if let Ok(collection) = Collection::parse(data, &LIMITS) {
        for index in 0..collection.len() {
            let _ = collection.face(index);
        }
        let _ = collection.best_match(FaceStyle::BOLD);
    }
    let Ok(face) = Face::parse(data, &LIMITS) else {
        return;
    };
    let _ = face.style();
    let _ = face.cid_map();
    if let Ok(sfnt) = face.standalone_sfnt() {
        let _ = Face::parse(&sfnt, &LIMITS);
    }
    let _ = face.metrics();
    let _ = face.family_name();
    let _ = face.postscript_name();
    read_optional_tables(&face);
    let black = Color {
        red: 0,
        green: 0,
        blue: 0,
        alpha: 1.0,
    };
    let mut used = GlyphSet::new();
    for c in TEXT.chars() {
        if let Some(g) = face.glyph(c) {
            used.entry_or_default(g).push(c);
        }
    }
    for g in 0..face.num_glyphs().min(256) {
        let g = GlyphId(g);
        let _ = face.advance(g);
        let _ = face.lsb(g);
        let _ = face.bbox(g);
        let _ = face.kern(g, GlyphId(g.0 ^ 1));
        let _ = face.gsub_single(*b"fina", g);
        let _ = face.gsub_ligature(*b"rlig", &[g, GlyphId(g.0 ^ 1)]);
        let _ = face.outline(g, &mut Null);
        let _ = face.color_glyph(g, 0, black);
        let _ = face.glyph_bitmap(g, 32);
    }
    if let Ok(subset) = subset(&face, &used)
        && subset.format == SubsetFormat::TrueType
    {
        let Ok(sub) = Face::parse(&subset.bytes, &FontLimits::default()) else {
            panic!("a subset must parse again");
        };
        for g in 0..sub.num_glyphs() {
            let _ = sub.outline(GlyphId(g), &mut Null);
        }
        let _ = subset.w_array();
    }
    if let Ok(owned) = FaceData::new(data.to_vec(), &LIMITS) {
        let mut stack = FontStack::new();
        stack.push(std::sync::Arc::new(owned));
        let _ = shape(TEXT, &stack, Direction::Rtl);
    }
});
