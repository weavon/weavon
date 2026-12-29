#![cfg(test)]
//! The face, mark and grid determine the measured box.
mod common;
use common::{arial, assemble};
use weavon_office_metrics::*;

#[test]
fn style_and_symbol_faces_keep_their_metrics() {
    let mut bold = arial();
    bold.os2.as_mut().unwrap().win[0] = 2030;
    let a = arial().build();
    let b = bold.build();
    let mut faces = Faces::default();
    for (family, bold, italic, bytes) in [
        ("Arial", false, false, &a),
        ("Arial", true, false, &b),
        ("Arial", false, true, &a),
        ("Symbol", false, false, &a),
        ("Wingdings", false, false, &b),
    ] {
        faces.insert(family, bold, italic, FontMetrics::parse(bytes, 0).unwrap());
    }
    let above = |name, b, i| LineMetrics::of(faces.get(name, b, i).unwrap()).ascent;
    assert_eq!(
        [
            above("arial", false, false),
            above("Arial", true, false),
            above("Arial", false, true),
            above("Symbol", false, false),
            above("Wingdings", false, false)
        ],
        [1854, 2030, 1854, 1854, 2030]
    );
    assert!(faces.get("Arial", true, true).is_none());
}
#[test]
fn symbol_bmp_and_supplementary_cmaps() {
    for (encoding, code, ch) in [(0u16, 0xf041u32, 'A'), (10, 0x1f642, '🙂')] {
        let mut tables = arial().tables();
        let mut cmap = vec![0, 0, 0, 1, 0, 3];
        cmap.extend(encoding.to_be_bytes());
        cmap.extend([0, 0, 0, 12, 0, 12, 0, 0]);
        cmap.extend(
            [28, 0, 1, code, code, 3]
                .into_iter()
                .flat_map(u32::to_be_bytes),
        );
        tables.push((*b"cmap", cmap));
        let data = assemble([0, 1, 0, 0], &tables, 0);
        let f = FontMetrics::parse(&data, 0).unwrap();
        assert_eq!(f.glyph_index(ch), Some(3));
        assert_eq!(f.glyph_index('B'), None);
    }
    let mut tables = arial().tables();
    tables.push((
        *b"cmap",
        [
            0, 1, 3, 1, 0, 12, 4, 32, 0, 4, 4, 1, 0, 65, 65535, 0, 65, 65535, 65473, 1, 0, 0,
        ]
        .into_iter()
        .flat_map(u16::to_be_bytes)
        .collect(),
    ));
    let data = assemble([0, 1, 0, 0], &tables, 0);
    assert_eq!(
        FontMetrics::parse(&data, 0).unwrap().glyph_index('A'),
        Some(2)
    );
}
#[test]
fn mark_extends_only_a_qualifying_final_line() {
    let visible = LineBox {
        above: 8.,
        below: 3.,
    };
    let mut mark = ParagraphMark {
        bounds: LineBox {
            above: 10.,
            below: 2.,
        },
        ..ParagraphMark::default()
    };
    assert_eq!(mark.finish(visible, 15), visible);
    mark.explicit_size = true;
    assert_eq!(mark.finish(visible, 15).height(), 13.);
    assert_eq!(mark.finish(visible, 16), visible);
    mark.explicit_size = false;
    mark.trailing_empty = true;
    assert_eq!(mark.finish(visible, 12).height(), 13.);
}
#[test]
fn exact_rational_dots() {
    assert_eq!(Sp::from_dots(600), Sp(72 * 65536));
    for v in [-1000000, -1, 0, 1, 1000000] {
        assert_eq!(Sp::from_dots(v).dots(), v);
    }
    assert_eq!(
        LayoutGrid::Word600Dpi.snap(Sp::from_points(20.698)),
        Sp::from_dots(172)
    );
}
