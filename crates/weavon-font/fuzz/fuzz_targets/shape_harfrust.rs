#![no_main]
//! Shapes a text in several scripts with arbitrary bytes as the font. Each
//! cluster must be a part of the text, and the clusters must be in order.

use libfuzzer_sys::fuzz_target;
use weavon_font::{
    Direction, FaceData, FontFeature, FontLimits, FontStack, ShapeOptions, VariationSetting,
    shape_harfrust,
};

const TEXT: &str = "office Ae\u{301} שָׁלוֹם السَّلَام لا क्षत्रिय र्कि বাংলা தமிழ் ที่นี่ ខ្ញុំ 日本 👩\u{200D}💻";

fuzz_target!(|data: &[u8]| {
    let Some((&[weight, small], font)) = data.split_first_chunk() else {
        return;
    };
    let limits = FontLimits {
        max_font_bytes: 1 << 20,
        ..FontLimits::default()
    };
    let Ok(face) = FaceData::new(font.to_vec(), &limits) else {
        return;
    };
    let stack = FontStack {
        faces: vec![std::sync::Arc::new(face)],
    };
    let options = ShapeOptions {
        features: &[FontFeature {
            tag: *b"smcp",
            value: u32::from(small),
        }],
        variations: &[VariationSetting {
            tag: *b"wght",
            value: 4.0 * f64::from(weight),
        }],
        ..ShapeOptions::default()
    };
    for direction in [Direction::Ltr, Direction::Rtl] {
        let Ok(mut run) = shape_harfrust(TEXT, &stack, direction, &options) else {
            continue;
        };
        if direction == Direction::Rtl {
            run.glyphs.reverse();
        }
        for glyph in &run.glyphs {
            assert!(!TEXT[glyph.cluster.clone()].is_empty());
        }
        assert!(run.glyphs.is_sorted_by_key(|glyph| glyph.cluster.start));
    }
});
