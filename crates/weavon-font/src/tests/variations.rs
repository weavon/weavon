//! Tests of the variable font tables with tables that the tests build.

use super::*;

fn fixed(v: f64) -> [u8; 4] {
    ((v * 65536.0) as i32).to_be_bytes()
}

fn fvar() -> Vec<u8> {
    let mut out = u16s(&[1, 0, 16, 2, 2, 20, 2, 14]);
    for (tag, min, default, max, flags, name) in [
        (b"wght", 100.0, 400.0, 900.0, 0, 256),
        (b"ZZZZ", -10.0, 0.0, 10.0, 1, 257),
    ] {
        out.extend(tag);
        out.extend([min, default, max].map(fixed).concat());
        out.extend(u16s(&[flags, name]));
    }
    for (name, wght, custom, postscript) in [(258, 700.0, 0.0, 259), (260, 100.0, -2.5, 0xFFFF)] {
        out.extend(u16s(&[name, 0]));
        out.extend([wght, custom].map(fixed).concat());
        out.extend(u16s(&[postscript]));
    }
    out
}

fn avar(records: &[(f64, f64)]) -> Vec<u8> {
    let mut out = u16s(&[1, 0, 0, 2]);
    out.extend(u16s(&[u16::try_from(records.len()).expect("count")]));
    for &(from, to) in records {
        for v in [from, to] {
            out.extend(i16b((v * 16384.0) as i16));
        }
    }
    out.extend(u16s(&[0]));
    out
}

fn gvar() -> Vec<u8> {
    let mut out = u16s(&[1, 0, 2, 0]);
    out.extend(28u32.to_be_bytes());
    out.extend(u16s(&[3, 0]));
    out.extend(28u32.to_be_bytes());
    out.extend(u16s(&[0, 0, 4, 4]));
    out.extend([0; 8]);
    out
}

fn variable_font(tables: Vec<([u8; 4], Vec<u8>)>) -> Vec<u8> {
    font(&[square(), square(), square()], Vec::new(), tables)
}

fn setting(tag: &[u8; 4], value: f64) -> VariationSetting {
    VariationSetting { tag: *tag, value }
}

fn normalize(tables: Vec<([u8; 4], Vec<u8>)>, settings: &[VariationSetting]) -> Vec<f32> {
    let bytes = variable_font(tables);
    let face = Face::parse(&bytes, &FontLimits::default()).expect("parse");
    let variations = face.variations().expect("tables").expect("variable font");
    let coordinates = variations.normalize(settings);
    coordinates.into_iter().map(|c| c.to_f32()).collect()
}

#[test]
fn reads_the_axes_and_the_named_instances() {
    let bytes = variable_font(vec![(*b"fvar", fvar())]);
    let face = Face::parse(&bytes, &FontLimits::default()).expect("parse");
    let variations = face.variations().expect("fvar").expect("variable font");
    let axes: Vec<_> = variations.axes().copied().collect();
    assert_eq!(
        axes,
        [
            VariationAxis {
                tag: *b"wght",
                min: 100.0,
                default: 400.0,
                max: 900.0,
                hidden: false,
                name_id: 256,
            },
            VariationAxis {
                tag: *b"ZZZZ",
                min: -10.0,
                default: 0.0,
                max: 10.0,
                hidden: true,
                name_id: 257,
            },
        ]
    );
    let instances: Vec<_> = variations
        .instances()
        .map(|i| {
            (
                i.subfamily_name_id,
                i.postscript_name_id,
                i.coordinates().collect::<Vec<_>>(),
            )
        })
        .collect();
    assert_eq!(
        instances,
        [
            (258, Some(259), vec![700.0, 0.0]),
            (260, None, vec![100.0, -2.5]),
        ]
    );
}

#[test]
fn normalizes_settings_to_the_range_of_each_axis() {
    let coordinates = |settings: &[_]| normalize(vec![(*b"fvar", fvar())], settings);
    assert_eq!(coordinates(&[]), [0.0, 0.0]);
    assert_eq!(coordinates(&[setting(b"wght", 250.0)]), [-0.5, 0.0]);
    assert_eq!(coordinates(&[setting(b"wght", 650.0)]), [0.5, 0.0]);
    assert_eq!(coordinates(&[setting(b"ZZZZ", 1e30)]), [0.0, 1.0]);
    assert_eq!(coordinates(&[setting(b"wght", -5.0)]), [-1.0, 0.0]);
    assert_eq!(coordinates(&[setting(b"wdth", 50.0)]), [0.0, 0.0]);
    assert_eq!(coordinates(&[setting(b"wght", f64::NAN)]), [0.0, 0.0]);
    assert_eq!(
        coordinates(&[setting(b"wght", 900.0), setting(b"wght", 100.0)]),
        [-1.0, 0.0]
    );
}

#[test]
fn avar_changes_the_positions_between_the_limits() {
    let coordinates = |records: &[(f64, f64)], value| {
        let tables = vec![(*b"fvar", fvar()), (*b"avar", avar(records))];
        normalize(tables, &[setting(b"wght", value)])[0]
    };
    let map = [
        (-1.0, -1.0),
        (-0.75, -0.5),
        (0.0, 0.0),
        (0.5, 0.25),
        (1.0, 1.0),
    ];
    assert_eq!(coordinates(&map, 100.0), -1.0);
    assert_eq!(coordinates(&map, 175.0), -0.5);
    assert_eq!(coordinates(&map, 250.0), -5461.0 / 16384.0);
    assert_eq!(coordinates(&map, 400.0), 0.0);
    assert_eq!(coordinates(&map, 650.0), 0.25);
    assert_eq!(coordinates(&map, 775.0), 0.625);
    assert_eq!(coordinates(&map, 650.0 + 500.0 / 65536.0), 4097.0 / 16384.0);
    assert_eq!(coordinates(&map[..4], 650.0), 0.5);
}

#[test]
fn gvar_tells_which_glyphs_change() {
    let bytes = variable_font(vec![(*b"fvar", fvar()), (*b"gvar", gvar())]);
    let face = Face::parse(&bytes, &FontLimits::default()).expect("parse");
    let variations = face.variations().expect("tables").expect("variable font");
    let changes = [0, 1, 2, 3, u16::MAX].map(|g| variations.has_glyph_variations(GlyphId(g)));
    assert_eq!(changes, [false, true, false, false, false]);
}

#[test]
fn a_font_without_axes_is_not_variable() {
    let mut no_axes = fvar();
    no_axes[8..10].fill(0);
    for tables in [vec![], vec![(*b"fvar", no_axes)]] {
        let bytes = variable_font(tables);
        let face = Face::parse(&bytes, &FontLimits::default()).expect("parse");
        assert!(face.variations().expect("no error").is_none());
    }
}

#[test]
fn variation_errors_name_the_table() {
    let map = [(-1.0, -1.0), (0.0, 0.0), (1.0, 1.0)];
    let good = [
        (*b"fvar", fvar()),
        (*b"avar", avar(&map)),
        (*b"gvar", gvar()),
    ];
    let error = |at: usize, change: fn(&mut Vec<u8>)| {
        let mut tables = good.to_vec();
        change(&mut tables[at].1);
        let bytes = variable_font(tables);
        let face = Face::parse(&bytes, &FontLimits::default()).expect("parse");
        face.variations().map(|v| v.is_some())
    };
    assert_eq!(error(0, |_| {}), Ok(true));
    for (at, tag) in [*b"fvar", *b"avar", *b"gvar"].into_iter().enumerate() {
        assert_eq!(
            error(at, |table| table.truncate(9)),
            Err(FontError::Truncated(tag))
        );
        assert!(matches!(
            error(at, |table| table[1] = 2),
            Err(FontError::BadTable { tag: t, .. }) if t == tag
        ));
    }
    assert!(matches!(
        error(1, |table| table[7] = 3),
        Err(FontError::BadTable { .. })
    ));
}

#[test]
fn damaged_variation_tables_do_not_panic() {
    let map = [(-1.0, -1.0), (-0.5, -0.25), (0.0, 0.0), (1.0, 1.0)];
    let good = [
        (*b"fvar", fvar()),
        (*b"avar", avar(&map)),
        (*b"gvar", gvar()),
    ];
    let read_all = |tables: Vec<([u8; 4], Vec<u8>)>| {
        let bytes = variable_font(tables);
        let face = Face::parse(&bytes, &FontLimits::default()).expect("parse");
        if let Ok(Some(variations)) = face.variations() {
            let _ = variations.axes().count();
            let _ = variations.instances().map(|i| i.coordinates().count());
            for value in [f64::MIN, -3.25, 0.0, 650.0, f64::MAX] {
                let settings = [setting(b"wght", value), setting(b"ZZZZ", value)];
                assert!(
                    variations
                        .normalize(&settings)
                        .iter()
                        .all(|c| (-16384..=16384).contains(&c.0))
                );
            }
            let _ = variations.has_glyph_variations(GlyphId(2));
        }
    };
    for table in 0..good.len() {
        for at in 0..good[table].1.len() {
            let mut short = good.to_vec();
            short[table].1.truncate(at);
            read_all(short);
            for byte in [0x00, 0x01, 0x7F, 0x80, 0xFF] {
                let mut damaged = good.to_vec();
                damaged[table].1[at] = byte;
                read_all(damaged);
            }
        }
    }
}
