//! Tests of the color palettes and the color glyphs with tables that the
//! tests build.

use super::*;

fn cpal() -> Vec<u8> {
    let mut out = u16s(&[0, 2, 2, 4]);
    out.extend(16u32.to_be_bytes());
    out.extend(u16s(&[0, 2]));
    out.extend([0, 0, 255, 255]);
    out.extend([255, 0, 0, 51]);
    out.extend([0, 255, 0, 255]);
    out.extend([255, 255, 255, 255]);
    out
}

const RED: Color = Color {
    red: 255,
    green: 0,
    blue: 0,
    alpha: 1.0,
};
const BLUE: Color = Color {
    red: 0,
    green: 0,
    blue: 255,
    alpha: 0.2,
};
const GREEN: Color = Color {
    red: 0,
    green: 255,
    blue: 0,
    alpha: 1.0,
};

fn paint(table: &[u8], children: &[(usize, Vec<u8>)]) -> Vec<u8> {
    let mut out = table.to_vec();
    for (field, child) in children {
        let offset = u32::try_from(out.len()).expect("offset").to_be_bytes();
        out[*field..field + 3].copy_from_slice(&offset[1..]);
        out.extend(child);
    }
    out
}

fn f2dot14(v: f64) -> [u8; 2] {
    i16b((v * 16384.0) as i16)
}

fn solid(entry: u16, alpha: f64) -> Vec<u8> {
    let mut out = vec![2];
    out.extend(u16s(&[entry]));
    out.extend(f2dot14(alpha));
    out
}

fn glyph(g: u16, child: Vec<u8>) -> Vec<u8> {
    let mut table = vec![10, 0, 0, 0];
    table.extend(u16s(&[g]));
    paint(&table, &[(1, child)])
}

fn wrapper(format: u8, values: &[[u8; 2]], child: Vec<u8>) -> Vec<u8> {
    let mut table = vec![format, 0, 0, 0];
    table.extend(values.concat());
    paint(&table, &[(1, child)])
}

fn composite(source: Vec<u8>, mode: u8, backdrop: Vec<u8>) -> Vec<u8> {
    paint(&[32, 0, 0, 0, mode, 0, 0, 0], &[(1, source), (5, backdrop)])
}

fn layers(count: u8, first: u32) -> Vec<u8> {
    let mut out = vec![1, count];
    out.extend(first.to_be_bytes());
    out
}

fn color_line(extend: u8, stops: &[(f64, u16, f64)]) -> Vec<u8> {
    let mut out = vec![extend];
    out.extend(u16s(&[u16::try_from(stops.len()).expect("count")]));
    for &(offset, entry, alpha) in stops {
        out.extend(f2dot14(offset));
        out.extend(u16s(&[entry]));
        out.extend(f2dot14(alpha));
    }
    out
}

fn colr(base: &[(u16, Vec<u8>)], layer_paints: &[Vec<u8>], clipped: Option<(u16, u16)>) -> Vec<u8> {
    let offset_list = |header: Vec<u8>, record: usize, paints: Vec<(Vec<u8>, &Vec<u8>)>| {
        let mut out = header;
        let mut pos = out.len() + record * paints.len();
        for (key, p) in &paints {
            out.extend(key);
            out.extend(u32::try_from(pos).expect("offset").to_be_bytes());
            pos += p.len();
        }
        for (_, p) in paints {
            out.extend(p);
        }
        out
    };
    let count = |n: usize| u32::try_from(n).expect("count").to_be_bytes().to_vec();
    let base_list = offset_list(
        count(base.len()),
        6,
        base.iter().map(|(g, p)| (u16s(&[*g]), p)).collect(),
    );
    let layer_list = offset_list(
        count(layer_paints.len()),
        4,
        layer_paints.iter().map(|p| (Vec::new(), p)).collect(),
    );
    let clip_list = clipped.map_or_else(Vec::new, |(start, end)| {
        let mut out = vec![1, 0, 0, 0, 1];
        out.extend(u16s(&[start, end]));
        out.extend([0, 0, 12, 1]);
        out.extend([0, 0, 500, 700].map(i16b).concat());
        out
    });
    let mut out = u16s(&[1, 0, 0, 0, 0, 0, 0]);
    let mut pos = 34;
    for part in [&base_list, &layer_list, &clip_list] {
        let offset = if part.is_empty() { 0 } else { pos };
        out.extend(u32::try_from(offset).expect("offset").to_be_bytes());
        pos += part.len();
    }
    out.extend([0; 8]);
    out.extend([base_list, layer_list, clip_list].concat());
    out
}

fn color_font(colr: Vec<u8>) -> Vec<u8> {
    font(
        &[square(), square(), square(), square()],
        Vec::new(),
        vec![(*b"COLR", colr), (*b"CPAL", cpal())],
    )
}

fn read(colr: Vec<u8>, g: u16) -> Result<Option<ColorGlyph>, FontError> {
    let bytes = color_font(colr);
    let face = Face::parse(&bytes, &FontLimits::default()).expect("parse");
    face.color_glyph(GlyphId(g), 0, Color::BLACK)
}

fn steps(paint: Vec<u8>) -> Vec<PaintOp> {
    let read = read(colr(&[(1, paint)], &[], None), 1);
    let color_glyph = read.expect("COLR").expect("color glyph");
    assert!(color_glyph.complete);
    color_glyph.ops
}

fn fill(color: Color) -> PaintOp {
    PaintOp::Fill(Fill::Solid(color))
}

fn clip(g: u16) -> PaintOp {
    PaintOp::PushClipGlyph(GlyphId(g))
}

#[test]
fn palettes_give_their_colors() {
    let bytes = color_font(colr(&[], &[], None));
    let face = Face::parse(&bytes, &FontLimits::default()).expect("parse");
    let palettes = face.color_palettes().expect("CPAL").expect("palettes");
    assert_eq!((palettes.palette_count(), palettes.color_count()), (2, 2));
    assert_eq!(palettes.color(0, 0), Some(RED));
    assert_eq!(palettes.color(0, 1), Some(BLUE));
    assert_eq!(palettes.color(1, 0), Some(GREEN));
    assert_eq!(palettes.color(2, 0), None);
    assert_eq!(palettes.color(0, 2), None);
}

fn colr_version_0() -> Vec<u8> {
    let mut out = u16s(&[0, 1]);
    out.extend(14u32.to_be_bytes());
    out.extend(20u32.to_be_bytes());
    out.extend(u16s(&[2, 1, 0, 2, 2, 0, 3, 0xFFFF]));
    out
}

#[test]
fn version_0_layers_are_a_glyph_and_a_color() {
    let bytes = color_font(colr_version_0());
    let face = Face::parse(&bytes, &FontLimits::default()).expect("parse");
    for (palette, first) in [(0, RED), (1, GREEN), (9, RED)] {
        let color_glyph = face
            .color_glyph(GlyphId(1), palette, BLUE)
            .expect("COLR")
            .expect("color glyph");
        assert!(color_glyph.complete);
        assert_eq!(
            color_glyph.ops,
            [
                clip(2),
                fill(first),
                PaintOp::PopClip,
                clip(3),
                fill(BLUE),
                PaintOp::PopClip,
            ]
        );
    }
    assert_eq!(face.color_glyph(GlyphId(2), 0, BLUE), Ok(None));
}

#[test]
fn a_layer_with_a_missing_glyph_or_color_is_left_out() {
    let mut table = colr_version_0();
    table[23] = 7;
    let color_glyph = read(table, 1).expect("COLR").expect("color glyph");
    assert!(!color_glyph.complete);
    assert_eq!(
        color_glyph.ops,
        [clip(3), fill(Color::BLACK), PaintOp::PopClip]
    );
}

#[test]
fn version_1_layers_and_shared_glyphs() {
    let table = colr(
        &[
            (1, layers(2, 0)),
            (2, glyph(3, solid(1, 0.5))),
            (3, solid(0, 1.0)),
        ],
        &[glyph(1, solid(0, 1.0)), {
            let mut out = vec![11];
            out.extend(u16s(&[2]));
            out
        }],
        Some((2, 3)),
    );
    let color_glyph = read(table.clone(), 1).expect("COLR").expect("color glyph");
    let half_blue = Color { alpha: 0.1, ..BLUE };
    let clip_box = PaintOp::PushClipBox(Rect {
        x_min: 0,
        y_min: 0,
        x_max: 500,
        y_max: 700,
    });
    assert_eq!(
        color_glyph.ops,
        [
            clip(1),
            fill(RED),
            PaintOp::PopClip,
            clip_box.clone(),
            clip(3),
            fill(half_blue),
            PaintOp::PopClip,
            PaintOp::PopClip,
        ]
    );
    let boxed = read(table, 3).expect("COLR").expect("color glyph");
    assert_eq!(boxed.ops, [clip_box, fill(RED), PaintOp::PopClip]);
}

#[test]
fn gradients_give_their_geometry_and_sorted_stops() {
    let stop = |offset, color| ColorStop { offset, color };
    let stops = [(1.0, 1, 1.0), (0.25, 0, 1.0), (1.0, 0, 1.0)];
    let line = |extend| ColorLine {
        stops: vec![stop(0.25, RED), stop(1.0, BLUE), stop(1.0, RED)],
        extend,
    };
    let gradient = |format: u8, values: &[i16], extend: u8| {
        let mut table = vec![format, 0, 0, 0];
        table.extend(values.iter().flat_map(|&v| i16b(v)));
        let ops = steps(glyph(2, paint(&table, &[(1, color_line(extend, &stops))])));
        match ops.as_slice() {
            [
                PaintOp::PushClipGlyph(_),
                PaintOp::Fill(fill),
                PaintOp::PopClip,
            ] => fill.clone(),
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(
        gradient(4, &[0, 0, 100, 0, 50, 50], 0),
        Fill::Linear {
            start: Point { x: 0.0, y: 0.0 },
            end: Point { x: 50.0, y: -50.0 },
            line: line(Extend::Pad),
        }
    );
    assert_eq!(
        gradient(6, &[1, 2, 3, 4, 5, 6], 1),
        Fill::Radial {
            start: Point { x: 1.0, y: 2.0 },
            start_radius: 3.0,
            end: Point { x: 4.0, y: 5.0 },
            end_radius: 6.0,
            line: line(Extend::Repeat),
        }
    );
    assert_eq!(
        gradient(8, &[7, 8, -0x4000, 0x1000], 2),
        Fill::Sweep {
            center: Point { x: 7.0, y: 8.0 },
            start_angle: 0.0,
            end_angle: 225.0,
            line: line(Extend::Reflect),
        }
    );
}

#[test]
fn gradients_without_an_extent_paint_nothing() {
    let two = [(0.0, 0, 1.0), (1.0, 1, 1.0)];
    let same = [(0.5, 0, 1.0), (0.5, 1, 1.0)];
    for (format, values, extend, stops) in [
        (4, [0, 0, 0, 0, 50, 50], 0, two.as_slice()),
        (4, [0, 0, 100, 100, 50, 50], 0, &two),
        (4, [0, 0, 100, 0, 0, 0], 0, &two),
        (4, [0, 0, 100, 0, 0, 100], 1, &same),
        (4, [0, 0, 100, 0, 0, 100], 0, &[]),
        (6, [0, 0, 5, 0, 0, 5], 0, &two),
        (6, [0, 0, 0, 9, 9, 0], 0, &two),
    ] {
        let mut table = vec![format, 0, 0, 0];
        table.extend(values.into_iter().flat_map(i16b));
        let ops = steps(glyph(2, paint(&table, &[(1, color_line(extend, stops))])));
        assert_eq!(ops, [clip(2), PaintOp::PopClip], "{format} {values:?}");
    }
}

#[test]
fn transformations_keep_their_center() {
    let child = || glyph(2, solid(0, 1.0));
    let matrix = {
        let values = [2.0, 0.5, -0.5, 3.0, 10.0, -20.0]
            .map(|v: f64| ((v * 65536.0) as i32).to_be_bytes())
            .concat();
        paint(&[12, 0, 0, 0, 0, 0, 0], &[(1, child()), (4, values)])
    };
    let quarter = f2dot14(0.5);
    for (table, expected) in [
        (matrix, [2.0, 0.5, -0.5, 3.0, 10.0, -20.0]),
        (
            wrapper(14, &[i16b(30), i16b(-40)], child()),
            [1.0, 0.0, 0.0, 1.0, 30.0, -40.0],
        ),
        (
            wrapper(16, &[f2dot14(0.5), f2dot14(1.5)], child()),
            [0.5, 0.0, 0.0, 1.5, 0.0, 0.0],
        ),
        (
            wrapper(
                18,
                &[f2dot14(0.5), f2dot14(1.5), i16b(100), i16b(200)],
                child(),
            ),
            [0.5, 0.0, 0.0, 1.5, 50.0, -100.0],
        ),
        (
            wrapper(20, &[f2dot14(0.5)], child()),
            [0.5, 0.0, 0.0, 0.5, 0.0, 0.0],
        ),
        (
            wrapper(22, &[f2dot14(0.5), i16b(100), i16b(200)], child()),
            [0.5, 0.0, 0.0, 0.5, 50.0, 100.0],
        ),
        (
            wrapper(24, &[quarter], child()),
            [0.0, 1.0, -1.0, 0.0, 0.0, 0.0],
        ),
        (
            wrapper(26, &[quarter, i16b(100), i16b(200)], child()),
            [0.0, 1.0, -1.0, 0.0, 300.0, 100.0],
        ),
        (
            wrapper(28, &[f2dot14(0.25), f2dot14(0.0)], child()),
            [1.0, 0.0, -1.0, 1.0, 0.0, 0.0],
        ),
        (
            wrapper(
                30,
                &[f2dot14(0.0), f2dot14(0.25), i16b(100), i16b(200)],
                child(),
            ),
            [1.0, 1.0, 0.0, 1.0, 0.0, -100.0],
        ),
    ] {
        let format = table[0];
        let ops = steps(table);
        let Some(PaintOp::PushTransform(t)) = ops.first() else {
            panic!("format {format}: {ops:?}");
        };
        for (value, expected) in [t.xx, t.yx, t.xy, t.yy, t.dx, t.dy]
            .into_iter()
            .zip(expected)
        {
            assert!((value - expected).abs() < 1e-3, "format {format}: {t:?}");
        }
        assert_eq!(
            ops[1..],
            [clip(2), fill(RED), PaintOp::PopClip, PaintOp::PopTransform]
        );
    }
}

#[test]
fn a_composite_paints_the_backdrop_first() {
    let table = composite(glyph(2, solid(0, 1.0)), 5, glyph(3, solid(1, 1.0)));
    assert_eq!(
        steps(table),
        [
            PaintOp::PushLayer(CompositeMode::SourceOver),
            clip(3),
            fill(BLUE),
            PaintOp::PopClip,
            PaintOp::PushLayer(CompositeMode::SourceIn),
            clip(2),
            fill(RED),
            PaintOp::PopClip,
            PaintOp::PopLayer,
            PaintOp::PopLayer,
        ]
    );
}

#[test]
fn a_glyph_without_an_outer_limit_is_an_error() {
    let unlimited = || solid(0, 1.0);
    let limited = || glyph(2, solid(1, 1.0));
    let (source, destination, over, inside) = (1, 2, 3, 5);
    for (table, bounded) in [
        (unlimited(), false),
        (wrapper(20, &[f2dot14(0.5)], unlimited()), false),
        (composite(unlimited(), source, limited()), false),
        (composite(limited(), source, unlimited()), true),
        (composite(unlimited(), destination, limited()), true),
        (composite(unlimited(), over, limited()), false),
        (composite(unlimited(), inside, limited()), true),
        (composite(unlimited(), 0, unlimited()), true),
    ] {
        let result = read(colr(&[(1, table.clone())], &[], None), 1);
        assert_eq!(result.is_ok(), bounded, "{result:?}");
        let result = read(colr(&[(1, table)], &[], Some((1, 1))), 1);
        assert!(result.is_ok(), "{result:?}");
    }
}

#[test]
fn a_cycle_ends_and_the_other_layers_stay() {
    let table = colr(
        &[(1, layers(2, 0))],
        &[layers(2, 0), glyph(2, solid(0, 1.0))],
        None,
    );
    let color_glyph = read(table, 1).expect("COLR").expect("color glyph");
    assert!(!color_glyph.complete);
    let layer = [clip(2), fill(RED), PaintOp::PopClip];
    assert_eq!(color_glyph.ops, [layer.clone(), layer].concat());
}

#[test]
fn shared_layers_cannot_grow_the_list_without_end() {
    let mut paints: Vec<Vec<u8>> = Vec::new();
    for level in 0..8u32 {
        for _ in 0..200 {
            paints.push(layers(200, 200 * (level + 1)));
        }
    }
    paints.extend(vec![glyph(2, solid(0, 1.0)); 200]);
    let table = colr(&[(1, layers(200, 0))], &paints, None);
    let color_glyph = read(table, 1).expect("COLR").expect("color glyph");
    assert!(!color_glyph.complete);
    assert!(color_glyph.ops.len() < 1 << 18);
}

#[test]
fn color_errors_name_the_table() {
    let good = || colr(&[(1, glyph(2, solid(0, 1.0)))], &[], None);
    assert!(read(good(), 1).is_ok_and(|g| g.is_some()));
    assert_eq!(
        read(good()[..20].to_vec(), 1),
        Err(FontError::Truncated(*b"COLR"))
    );
    let table = colr(&[(1, glyph(2, solid(7, 1.0)))], &[], None);
    assert!(matches!(
        read(table, 1),
        Err(FontError::BadTable { tag, .. }) if tag == *b"COLR"
    ));
    let bytes = font(
        &[square(), square(), square(), square()],
        Vec::new(),
        vec![(*b"COLR", good()), (*b"CPAL", cpal()[..20].to_vec())],
    );
    let face = Face::parse(&bytes, &FontLimits::default()).expect("parse");
    let result = face.color_glyph(GlyphId(1), 0, Color::BLACK);
    assert_eq!(result, Err(FontError::Truncated(*b"CPAL")));
    let result = face.color_glyph(GlyphId(2), 0, Color::BLACK);
    assert_eq!(result, Ok(None));
}

fn is_nested(ops: &[PaintOp]) -> bool {
    let mut open = Vec::new();
    for op in ops {
        let expected = match op {
            PaintOp::Fill(_) => continue,
            PaintOp::PushTransform(_) => {
                open.push(PaintOp::PopTransform);
                continue;
            }
            PaintOp::PushClipGlyph(_) | PaintOp::PushClipBox(_) => {
                open.push(PaintOp::PopClip);
                continue;
            }
            PaintOp::PushLayer(_) => {
                open.push(PaintOp::PopLayer);
                continue;
            }
            pop => pop,
        };
        if open.pop().as_ref() != Some(expected) {
            return false;
        }
    }
    open.is_empty()
}

#[test]
fn damaged_color_tables_do_not_panic_and_keep_the_steps_in_pairs() {
    let gradient = {
        let table = [vec![8, 0, 0, 0], u16s(&[1, 2, 3, 4])].concat();
        let line = color_line(1, &[(0.0, 0, 1.0), (1.0, 1, 0.5)]);
        paint(&table, &[(1, line)])
    };
    let table = colr(
        &[(1, layers(2, 0)), (2, glyph(3, gradient))],
        &[
            composite(glyph(1, solid(0, 1.0)), 3, vec![11, 0, 2]),
            wrapper(26, &[f2dot14(0.5); 3], glyph(2, solid(1, 1.0))),
        ],
        Some((1, 3)),
    );
    let read_all = |table: Vec<u8>| {
        let bytes = color_font(table);
        let face = Face::parse(&bytes, &FontLimits::default()).expect("parse");
        for g in 0..4 {
            if let Ok(Some(color_glyph)) = face.color_glyph(GlyphId(g), 0, Color::BLACK) {
                assert!(is_nested(&color_glyph.ops));
            }
        }
    };
    for table in [table, colr_version_0()] {
        for at in 0..table.len() {
            read_all(table[..at].to_vec());
            for byte in [0, 1, 2, 11, 0x40, 0x7F, 0x80, 0xFF] {
                let mut damaged = table.clone();
                damaged[at] = byte;
                read_all(damaged);
            }
        }
    }
}
