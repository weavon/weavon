//! Tests of the full shaper with small fonts. `tests/harfbuzz_parity.rs`
//! compares it with HarfBuzz on the fonts of the system.

use super::*;

fn layout(features: &[(&[u8; 4], Vec<u8>)]) -> Vec<u8> {
    let count = u16::try_from(features.len()).expect("few features");
    let len = |part: &[u8]| u16::try_from(part.len()).expect("a short part");

    let mut scripts = u16s(&[1]);
    scripts.extend(b"DFLT");
    scripts.extend(u16s(&[8, 4, 0, 0, 0xFFFF, count]));
    scripts.extend((0..count).flat_map(u16::to_be_bytes));

    let mut feature_list = u16s(&[count]);
    let mut lookup_list = u16s(&[count]);
    let mut lookups = Vec::new();
    for (index, (tag, lookup)) in (0..count).zip(features) {
        feature_list.extend(*tag);
        feature_list.extend(u16s(&[2 + 6 * count + 6 * index]));
        lookup_list.extend(u16s(&[2 + 2 * count + len(&lookups)]));
        lookups.extend(lookup);
    }
    for index in 0..count {
        feature_list.extend(u16s(&[0, 1, index]));
    }
    lookup_list.extend(lookups);

    let mut table = u16s(&[1, 0, 10, 10 + len(&scripts)]);
    table.extend(u16s(&[10 + len(&scripts) + len(&feature_list)]));
    table.extend([scripts, feature_list, lookup_list].concat());
    table
}

fn lookup(kind: u16, subtable: &[u16]) -> Vec<u8> {
    u16s(&[&[kind, 0, 1, 8], subtable].concat())
}

const A: u16 = 1;
const B: u16 = 2;
const ACUTE: u16 = 3;
const A_B: u16 = 4;
const SMALL: u16 = 5;

fn latin_font() -> Vec<u8> {
    let cmap = build_cmap(&[
        (u32::from(' '), 6),
        (u32::from('a'), A),
        (u32::from('b'), B),
        (0x0301, ACUTE),
    ])
    .expect("cmap");
    let ligature = lookup(4, &[1, 8, 1, 14, 1, 1, A, 1, 4, A_B, 2, B]);
    let small = lookup(1, &[2, 10, 2, SMALL, SMALL, 1, 2, A, B]);
    let kerning = (-40_i16).cast_unsigned();
    let pair = lookup(2, &[1, 12, 4, 0, 1, 18, 1, 1, B, 1, A, kerning]);
    let mark = lookup(
        4,
        &[
            1, 12, 18, 1, 24, 36, 1, 1, ACUTE, 1, 1, A, 1, 0, 6, 1, 100, 600, 1, 4, 1, 250, 700,
        ],
    );
    let extra = vec![
        (*b"GSUB", layout(&[(b"liga", ligature), (b"smcp", small)])),
        (*b"GPOS", layout(&[(b"kern", pair), (b"mark", mark)])),
    ];
    font(&vec![square(); 7], cmap, extra)
}

fn plain_font(characters: &[char]) -> Vec<u8> {
    let map: Vec<(u32, u16)> = characters.iter().map(|&c| u32::from(c)).zip(1..).collect();
    let cmap = build_cmap(&map).expect("cmap");
    font(&vec![square(); map.len() + 1], cmap, vec![])
}

fn stack(fonts: Vec<Vec<u8>>) -> FontStack {
    let parse = |data| FaceData::new(data, &FontLimits::default()).expect("parse");
    FontStack {
        faces: fonts.into_iter().map(parse).map(Arc::new).collect(),
    }
}

fn shape_with(text: &str, stack: &FontStack, direction: Direction) -> PositionedRun {
    shape_harfrust(text, stack, direction, &ShapeOptions::default()).expect("shape")
}

fn glyphs<'a>(run: &PositionedRun, text: &'a str) -> Vec<(usize, u16, &'a str)> {
    let source = |g: &PositionedGlyph| &text[g.cluster.clone()];
    run.glyphs
        .iter()
        .map(|g| (g.face, g.glyph.0, source(g)))
        .collect()
}

#[test]
fn features_start_and_stop_the_substitutions() {
    let stack = stack(vec![latin_font()]);
    let ids = |features: &[(&[u8; 4], u32)]| -> Vec<u16> {
        let features: Vec<FontFeature> = features
            .iter()
            .map(|&(tag, value)| FontFeature { tag: *tag, value })
            .collect();
        let options = ShapeOptions {
            features: &features,
            ..ShapeOptions::default()
        };
        let run = shape_harfrust("ab", &stack, Direction::Ltr, &options).expect("shape");
        run.glyphs.iter().map(|g| g.glyph.0).collect()
    };
    assert_eq!(ids(&[]), [A_B]);
    assert_eq!(ids(&[(b"liga", 0)]), [A, B]);
    assert_eq!(ids(&[(b"liga", 0), (b"smcp", 1)]), [SMALL, SMALL]);
}

#[test]
fn a_mark_moves_to_its_base_and_a_pair_moves_closer() {
    let stack = stack(vec![latin_font()]);
    let text = "a\u{301}ba";
    let run = shape_with(text, &stack, Direction::Ltr);
    assert_eq!(
        glyphs(&run, text),
        [
            (0, A, "a\u{301}"),
            (0, ACUTE, "a\u{301}"),
            (0, B, "b"),
            (0, A, "a")
        ]
    );
    let distances: Vec<_> = run
        .glyphs
        .iter()
        .map(|g| (g.x_offset, g.y_offset, g.advance))
        .collect();
    assert_eq!(
        distances,
        [
            (0, 0, 510),
            (250 - 100 - 510, 700 - 600, 0),
            (0, 0, 520 - 40),
            (0, 0, 510)
        ]
    );
}

#[test]
fn each_cluster_uses_the_first_font_that_has_all_of_it() {
    let stack = stack(vec![
        latin_font(),
        plain_font(&['\u{5B8}', 'ל', 'ש']),
        plain_font(&['é', 'क']),
    ]);
    let text = "ab שלe\u{301}";
    let run = shape_with(text, &stack, Direction::Ltr);
    let faces: Vec<_> = glyphs(&run, text);
    assert_eq!(
        faces,
        [
            (0, A_B, "ab"),
            (0, 6, " "),
            (1, 3, "ש"),
            (1, 2, "ל"),
            (2, 1, "e\u{301}")
        ]
    );
    assert!(run.missing_chars.is_empty());

    let run = shape_with(text, &stack, Direction::Rtl);
    let sources: Vec<&str> = glyphs(&run, text).iter().map(|g| g.2).collect();
    assert_eq!(sources, ["e\u{301}", "ל", "ש", " ", "b", "a"]);
}

#[test]
fn an_arabic_letter_joins_a_letter_of_a_different_font() {
    let arabic_font = |letter: char| {
        let form = |glyph| lookup(1, &[2, 8, 1, glyph, 1, 1, 1]);
        let gsub = layout(&[(b"init", form(2)), (b"fina", form(3))]);
        let cmap = build_cmap(&[(u32::from(letter), 1)]).expect("cmap");
        font(&vec![square(); 4], cmap, vec![(*b"GSUB", gsub)])
    };
    let stack = stack(vec![arabic_font('ب'), arabic_font('ا')]);
    let run = shape_with("با", &stack, Direction::Rtl);
    assert_eq!(glyphs(&run, "با"), [(1, 3, "ا"), (0, 2, "ب")]);
}

fn variable_font() -> Vec<u8> {
    let fvar = [
        u16s(&[1, 0, 16, 2, 1, 20, 0, 8]),
        b"wght".to_vec(),
        u16s(&[0, 0, 0, 0, 100, 0, 0, 256]),
    ];
    let header = [1, 0, 0, 20, 0, 0, 0, 0, 0, 0];
    let store = [1, 0, 12, 1, 0, 22];
    let regions = [1, 1, 0, 0x4000, 0x4000];
    let deltas = [2, 1, 1, 0, 0, 50];
    let hvar = [&header[..], &store, &regions, &deltas].concat();
    let extra = vec![(*b"fvar", fvar.concat()), (*b"HVAR", u16s(&hvar))];
    let cmap = build_cmap(&[(u32::from('x'), 1)]).expect("cmap");
    font(&vec![square(); 2], cmap, extra)
}

#[test]
fn the_axis_values_change_the_advances() {
    let stack = stack(vec![variable_font()]);
    let advance = |value| {
        let options = ShapeOptions {
            variations: &[VariationSetting {
                tag: *b"wght",
                value,
            }],
            ..ShapeOptions::default()
        };
        let run = shape_harfrust("x", &stack, Direction::Ltr, &options).expect("shape");
        run.glyphs[0].advance
    };
    assert_eq!([0.0, 50.0, 100.0].map(advance), [510, 535, 560]);
}

fn shared_lookup(lookups: u16, subtables: u16) -> Vec<u8> {
    let repeat = |value: u16, count: u16| u16s(&vec![value; usize::from(count)]);
    [
        u16s(&[1, 0, 10, 30, 42 + 2 * lookups]),
        [&u16s(&[1])[..], b"DFLT", &u16s(&[8, 4, 0, 0, 0xFFFF, 1, 0])].concat(),
        [&u16s(&[1])[..], b"liga", &u16s(&[8, 0, lookups])].concat(),
        (0..lookups).flat_map(u16::to_be_bytes).collect(),
        [u16s(&[lookups]), repeat(2 + 2 * lookups, lookups)].concat(),
        [
            u16s(&[1, 0, subtables]),
            repeat(6 + 2 * subtables, subtables),
        ]
        .concat(),
        u16s(&[1, 6, 1, 1, 1, 1]),
    ]
    .concat()
}

#[test]
fn a_font_with_too_many_subtables_is_an_error() {
    let shape_x = |tag: [u8; 4], table: Vec<u8>| {
        let cmap = build_cmap(&[(u32::from('x'), 1)]).expect("cmap");
        let stack = stack(vec![font(&vec![square(); 3], cmap, vec![(tag, table)])]);
        shape_harfrust("x", &stack, Direction::Ltr, &ShapeOptions::default())
            .map(|run| run.glyphs[0].glyph.0)
            .map_err(|error| match error {
                FontError::BadTable { tag, .. } => tag,
                other => panic!("{other}"),
            })
    };
    assert_eq!(shape_x(*b"GSUB", shared_lookup(2, 16_384)), Ok(2));
    assert_eq!(shape_x(*b"GSUB", shared_lookup(3, 16_384)), Err(*b"GSUB"));
    assert_eq!(shape_x(*b"GPOS", shared_lookup(3, 16_384)), Err(*b"GPOS"));

    let chain = |subtables| u16s(&[0, 1, 0, 16, 0, 0, 0, subtables]);
    let morx = |chains: &[Vec<u8>]| {
        let count = u16::try_from(chains.len()).expect("few chains");
        [u16s(&[2, 0, 0, count]), chains.concat()].concat()
    };
    assert_eq!(shape_x(*b"morx", morx(&[chain(1024)])), Ok(1));
    let two_chains = morx(&[chain(1024), chain(1)]);
    assert_eq!(shape_x(*b"morx", two_chains), Err(*b"morx"));
    assert_eq!(shape_x(*b"kerx", u16s(&[2, 0, 0, 1024])), Ok(1));
    assert_eq!(shape_x(*b"kerx", u16s(&[2, 0, 0, 1025])), Err(*b"kerx"));
}

#[test]
fn a_character_that_no_font_has_is_missing_once() {
    let stack = stack(vec![latin_font(), plain_font(&['ש'])]);
    let text = "a☃ש☃\u{200B}क";
    let run = shape_with(text, &stack, Direction::Ltr);
    assert_eq!(run.missing_chars, ['☃', 'क']);
    let missing: Vec<&str> = glyphs(&run, text)
        .iter()
        .filter(|g| g.1 == 0)
        .map(|g| g.2)
        .collect();
    assert_eq!(missing, ["☃", "☃", "क"]);

    let run = shape_with(text, &FontStack::new(), Direction::Ltr);
    assert!(run.glyphs.is_empty());
    assert!(shape_with("", &stack, Direction::Rtl).glyphs.is_empty());
}

#[test]
fn damaged_lookups_do_not_stop_the_shaper() {
    let good = latin_font();
    let face = Face::parse(&good, &FontLimits::default()).expect("parse");
    let ranges = [*b"GSUB", *b"GPOS"].map(|tag| {
        let table = face.find_table(tag).expect("table");
        let start = table.as_ptr() as usize - good.as_ptr() as usize;
        start..start + table.len()
    });
    for at in ranges.into_iter().flatten() {
        for value in [0, 1, 0x7F, 0xFF] {
            let mut data = good.clone();
            data[at] = value;
            let stack = stack(vec![data]);
            let options = ShapeOptions::default();
            match shape_harfrust("ab a\u{301}ba", &stack, Direction::Ltr, &options) {
                Ok(run) => assert!(!run.glyphs.is_empty(), "byte {at} = {value}"),
                Err(error) => assert!(matches!(error, FontError::BadTable { .. }), "{error}"),
            }
        }
    }
}
