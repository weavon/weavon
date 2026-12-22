//! Tests of the `MATH` table with a table that the tests build.

use super::*;

fn value(v: i16) -> Vec<u8> {
    let mut out = v.to_be_bytes().to_vec();
    out.extend([0, 0]);
    out
}

fn constants() -> Vec<u8> {
    let mut out = u16s(&[100, 101, 102, 103]);
    for i in 4..55 {
        out.extend(value(100 + i));
    }
    out.extend(u16s(&[155]));
    out
}

fn with_offsets(fixed: &[u8], subtables: &[Vec<u8>], tail: &[u8]) -> Vec<u8> {
    let mut pos = fixed.len() + 2 * subtables.len() + tail.len();
    let mut out = fixed.to_vec();
    for s in subtables {
        let offset = if s.is_empty() { 0 } else { pos };
        out.extend(u16s(&[u16::try_from(offset).expect("offset")]));
        pos += s.len();
    }
    out.extend(tail);
    out.extend(subtables.concat());
    out
}

fn glyph_info() -> Vec<u8> {
    let coverage = u16s(&[1, 1, 1]);
    let per_glyph = |v: i16| {
        let mut tail = u16s(&[1]);
        tail.extend(value(v));
        with_offsets(&[], std::slice::from_ref(&coverage), &tail)
    };
    let mut kern = u16s(&[2]);
    for v in [100, 300, -10, -20, -30] {
        kern.extend(value(v));
    }
    let info = {
        let mut out = u16s(&[12, 1]);
        out.extend(u16s(&[18, 0, 0, 0]));
        out.extend(&coverage);
        out.extend(&kern);
        out
    };
    with_offsets(
        &[],
        &[per_glyph(40), per_glyph(250), coverage.clone(), info],
        &[],
    )
}

fn variants() -> Vec<u8> {
    let vertical = {
        let mut out = u16s(&[12, 2, 2, 1200, 3, 1800]);
        out.extend(value(7));
        out.extend(u16s(&[3]));
        out.extend(u16s(&[1, 0, 50, 500, 0]));
        out.extend(u16s(&[2, 60, 70, 300, 1]));
        out.extend(u16s(&[3, 80, 0, 400, 0]));
        out
    };
    let horizontal = u16s(&[0, 1, 3, 900]);
    let vertical_coverage = u16s(&[1, 1, 1]);
    let horizontal_coverage = u16s(&[1, 1, 2]);
    let mut out = u16s(&[25, 14, 20, 1, 1, 26]);
    out.extend(u16s(&[u16::try_from(26 + vertical.len()).expect("offset")]));
    out.extend(vertical_coverage);
    out.extend(horizontal_coverage);
    out.extend(vertical);
    out.extend(horizontal);
    out
}

fn math_table() -> Vec<u8> {
    with_offsets(
        &0x0001_0000u32.to_be_bytes(),
        &[constants(), glyph_info(), variants()],
        &[],
    )
}

fn math_font(math: Vec<u8>) -> Vec<u8> {
    font(
        &[square(), square(), square(), square()],
        Vec::new(),
        vec![(*b"MATH", math)],
    )
}

#[test]
fn math_table_constants_keep_the_table_order() {
    let bytes = math_font(math_table());
    let face = Face::parse(&bytes, &FontLimits::default()).expect("parse");
    let math = face.math().expect("MATH").expect("table");
    let c = math.constants().expect("constants");
    assert_eq!(c.script_percent_scale_down, 100);
    assert_eq!(c.display_operator_min_height, 103);
    assert_eq!(c.math_leading, 104);
    assert_eq!(c.axis_height, 105);
    assert_eq!(c.superscript_shift_up, 111);
    assert_eq!(c.fraction_rule_thickness, 138);
    assert_eq!(c.radical_kern_after_degree, 154);
    assert_eq!(c.radical_degree_bottom_raise_percent, 155);
}

#[test]
fn math_table_gives_the_values_of_a_glyph() {
    let bytes = math_font(math_table());
    let face = Face::parse(&bytes, &FontLimits::default()).expect("parse");
    let math = face.math().expect("MATH").expect("table");
    let (covered, other) = (GlyphId(1), GlyphId(2));
    assert_eq!(math.italics_correction(covered), Some(40));
    assert_eq!(math.italics_correction(other), None);
    assert_eq!(math.top_accent_attachment(covered), Some(250));
    assert_eq!(math.top_accent_attachment(other), None);
    assert!(math.is_extended_shape(covered));
    assert!(!math.is_extended_shape(other));
}

#[test]
fn math_table_kern_uses_the_height_ranges() {
    let bytes = math_font(math_table());
    let face = Face::parse(&bytes, &FontLimits::default()).expect("parse");
    let math = face.math().expect("MATH").expect("table");
    let kern = math
        .kern(GlyphId(1), MathCorner::TopRight)
        .expect("top right");
    let values = [-500, 99, 100, 299, 300, 40_000].map(|h| kern.value_at(h));
    assert_eq!(values, [-10, -10, -20, -20, -30, -30]);
    for corner in [
        MathCorner::TopLeft,
        MathCorner::BottomRight,
        MathCorner::BottomLeft,
    ] {
        assert!(math.kern(GlyphId(1), corner).is_none(), "{corner:?}");
    }
    assert!(math.kern(GlyphId(2), MathCorner::TopRight).is_none());
}

#[test]
fn math_table_gives_variants_and_assembly_parts() {
    let bytes = math_font(math_table());
    let face = Face::parse(&bytes, &FontLimits::default()).expect("parse");
    let math = face.math().expect("MATH").expect("table");
    assert_eq!(math.min_connector_overlap(), 25);

    let tall = math
        .construction(GlyphId(1), MathStretch::Vertical)
        .expect("vertical");
    let sizes: Vec<_> = tall.variants().map(|v| (v.glyph.0, v.advance)).collect();
    assert_eq!(sizes, [(2, 1200), (3, 1800)]);
    let assembly = tall.assembly().expect("assembly");
    assert_eq!(assembly.italics_correction(), 7);
    let part = |glyph, start_connector, end_connector, full_advance, is_extender| MathPart {
        glyph: GlyphId(glyph),
        start_connector,
        end_connector,
        full_advance,
        is_extender,
    };
    assert_eq!(
        assembly.parts().collect::<Vec<_>>(),
        [
            part(1, 0, 50, 500, false),
            part(2, 60, 70, 300, true),
            part(3, 80, 0, 400, false),
        ]
    );

    let wide = math
        .construction(GlyphId(2), MathStretch::Horizontal)
        .expect("horizontal");
    let sizes: Vec<_> = wide.variants().map(|v| (v.glyph.0, v.advance)).collect();
    assert_eq!(sizes, [(3, 900)]);
    assert!(wide.assembly().is_none());

    assert!(
        math.construction(GlyphId(1), MathStretch::Horizontal)
            .is_none()
    );
    assert!(
        math.construction(GlyphId(2), MathStretch::Vertical)
            .is_none()
    );
}

#[test]
fn math_table_errors_name_the_table() {
    let parse = |math: Vec<u8>| {
        let bytes = math_font(math);
        let face = Face::parse(&bytes, &FontLimits::default()).expect("parse");
        face.math().map(|t| t.is_some())
    };
    assert_eq!(parse(math_table()), Ok(true));
    let mut version = math_table();
    version[1] = 2;
    assert!(matches!(
        parse(version),
        Err(FontError::BadTable { tag, .. }) if tag == *b"MATH"
    ));
    let mut far_constants = math_table();
    far_constants[4..6].copy_from_slice(&u16::MAX.to_be_bytes());
    for truncated in [
        math_table()[..8].to_vec(),
        math_table()[..100].to_vec(),
        far_constants,
    ] {
        assert_eq!(parse(truncated), Err(FontError::Truncated(*b"MATH")));
    }
    let main = main_font();
    let face = Face::parse(&main, &FontLimits::default()).expect("parse");
    assert!(face.math().expect("no table is not an error").is_none());
}

fn read_all(bytes: &[u8]) {
    let Ok(face) = Face::parse(bytes, &FontLimits::default()) else {
        return;
    };
    let Ok(Some(math)) = face.math() else { return };
    for g in (0..face.num_glyphs()).map(GlyphId) {
        let _ = math.italics_correction(g);
        let _ = math.top_accent_attachment(g);
        let _ = math.is_extended_shape(g);
        for corner in [
            MathCorner::TopRight,
            MathCorner::TopLeft,
            MathCorner::BottomRight,
            MathCorner::BottomLeft,
        ] {
            if let Some(kern) = math.kern(g, corner) {
                let _ = kern.value_at(i32::MIN);
                let _ = kern.value_at(i32::MAX);
            }
        }
        for stretch in [MathStretch::Vertical, MathStretch::Horizontal] {
            if let Some(c) = math.construction(g, stretch) {
                let _ = c.variants().count();
                let _ = c.assembly().map(|a| a.parts().count());
            }
        }
    }
}

#[test]
fn math_table_with_damaged_bytes_does_not_panic() {
    let table = math_table();
    for len in 0..table.len() {
        read_all(&math_font(table[..len].to_vec()));
    }
    for at in 0..table.len() {
        for byte in [0x00, 0x01, 0x7F, 0xFF] {
            let mut damaged = table.clone();
            damaged[at] = byte;
            read_all(&math_font(damaged));
        }
    }
}
